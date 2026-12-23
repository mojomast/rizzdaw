//! Pedalboard canvas: the serial insert chain as wired pedal nodes.
//!
//! The board replaces the vertical chain list: each device is a mini pedal
//! enclosure in family colors, chained left to right by sagging patch cables
//! from the track input jack to the output jack. Nodes are in-app drag
//! sources and the strip is their drop target, so reordering is one direct
//! gesture with live insertion feedback; library entries drag in as new
//! insertions at the gap under the pointer. Nothing mutates mid-drag — the
//! document changes once, on drop, as a single undoable edit.
//!
//! Layout is auto-flow in chain order only: the serial chain IS the spatial
//! arrangement, so there is no persisted free-form position state.
//! The experimental workspace uses compact serial cards instead of pedal
//! miniatures. Both presentations share the scroll, drop and node handlers.

#[cfg(feature = "workspace-experimental")]
#[path = "board/rail.rs"]
mod rail;
#[cfg(feature = "workspace-experimental")]
#[path = "board/strip.rs"]
mod strip;
#[cfg(feature = "workspace-experimental")]
pub(crate) use rail::escape;
#[cfg(feature = "workspace-experimental")]
pub use strip::view;

use std::sync::Arc;

use rizz_core::edit::DeviceTarget;
use rizz_core::{BuiltinKind, DeviceId, DeviceKind, DeviceSlot};
#[cfg(not(feature = "workspace-experimental"))]
use rizzdaw_rune::design::LABEL;
use rizzdaw_rune::design::{CAPTION, Tokens};
use rune::{Anim, Color, El, Key, el, text};
#[cfg(not(feature = "workspace-experimental"))]
use rune::{LineCap, Shape, TextStyle, canvas};

use super::Studio;
#[cfg(not(feature = "workspace-experimental"))]
use super::fx::{PedalColors, dark, light, pedal_colors};

/// In-app payload carried by a board node drag: reorder this device.
pub struct DeviceDrag {
    pub device: DeviceId,
    #[cfg(feature = "workspace-experimental")]
    source: rail::Binding,
}

/// In-app payload carried by a library entry drag: insert a new device.
pub struct LibraryDrag {
    pub kind: BuiltinKind,
}

/// The chain-local interaction slot is cleared by FX on a chain switch. A
/// popup, keyboard gap chooser and library drop preview are mutually exclusive.
pub(super) enum NodeMenu {
    Popup(Popup),
    #[cfg(feature = "workspace-experimental")]
    Gaps(rail::Choice),
    #[cfg(feature = "workspace-experimental")]
    Library(rail::Binding),
}

fn popup(s: &Studio) -> Option<Popup> {
    match &s.fx.board_menu {
        Some(NodeMenu::Popup(menu)) => Some(*menu),
        _ => None,
    }
}

/// Open pedal-node context menu. `anchor` is in board-local points, not window
/// points: `fx::view` adds the board's rack position when it mounts the menu
/// layer above the inspector and library.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Popup {
    pub device: DeviceId,
    pub target: DeviceTarget,
    pub anchor: [f32; 2],
    pub hot: usize,
}

/// Node width in points at the comfortable, unscaled board size. Consistent
/// sizing is what makes the strip read as signal flow rather than a pile of
/// boxes.
pub const NODE_W: f32 = 96.0;
pub const NODE_H: f32 = 62.0;
/// Horizontal cable run between two neighboring nodes at scale 1.
pub const GAP: f32 = 36.0;
#[cfg(test)]
pub const STRIDE: f32 = NODE_W + GAP;
/// Left padding inside the scrolled content at scale 1.
const PAD: f32 = 20.0;
/// Cable run from the input jack to the first node's input at scale 1.
const RUN_IN: f32 = 44.0;
/// Cable run from the last node's output to the output jack at scale 1.
const RUN_OUT: f32 = 46.0;
/// Cable run across an empty board at scale 1.
const EMPTY_RUN: f32 = 240.0;
/// X of the first node's left edge in content coordinates at scale 1.
#[cfg(test)]
const X0: f32 = PAD + RUN_IN;
/// Smallest board scale: the mini-pedal is about 56 pt wide here and its
/// label, LED and footswitch still survive as readable hardware details.
const MIN_SCALE: f32 = 0.58;

#[cfg(not(feature = "workspace-experimental"))]
fn micro(scale: f32) -> TextStyle {
    let size = (10.0 * scale).clamp(7.2, 10.0);
    TextStyle::new(size, 650.0).lh(size + 2.0)
}

/// Scale the node and its cable runs to the strip's height. The nominal pedal
/// needs roughly 76 pt of vertical room once its inset margins are included;
/// below that the whole miniature shrinks uniformly instead of clipping its
/// footswitch into the strip floor.
pub fn scale_for_strip(strip_h: f32) -> f32 {
    if !strip_h.is_finite() || strip_h <= 0.0 {
        return MIN_SCALE;
    }
    ((strip_h - 8.0).max(0.0) / (NODE_H + 14.0)).clamp(MIN_SCALE, 1.0)
}

/// Board geometry at one adaptive scale. Horizontal geometry scales with the
/// node: shrinking only the boxes would leave oversized empty cable spans,
/// while shrinking everything preserves the signal-flow rhythm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub scale: f32,
    pub node_w: f32,
    pub node_h: f32,
    pub gap: f32,
    pub pad: f32,
    pub run_in: f32,
    pub run_out: f32,
}

impl Metrics {
    fn new(scale: f32) -> Self {
        Self {
            scale,
            node_w: NODE_W * scale,
            node_h: NODE_H * scale,
            gap: GAP * scale,
            pad: PAD * scale,
            run_in: RUN_IN * scale,
            run_out: RUN_OUT * scale,
        }
    }

    #[cfg(test)]
    fn standard() -> Self {
        Self::new(1.0)
    }

    pub fn for_strip(strip_h: f32) -> Self {
        Self::new(scale_for_strip(strip_h))
    }

    fn stride(self) -> f32 {
        self.node_w + self.gap
    }

    fn x0(self) -> f32 {
        self.pad + self.run_in
    }

    fn empty_run(self) -> f32 {
        EMPTY_RUN * self.scale
    }

    /// Content width for a chain of `len` devices.
    pub fn content_width(self, len: usize) -> f32 {
        if len == 0 {
            return self.pad + self.empty_run() + self.pad;
        }
        self.x0() + (len - 1) as f32 * self.stride() + self.node_w + self.run_out + self.pad
    }

    /// Insertion gap under content-space `x` for a chain of `len` devices.
    /// Gap `j` inserts before the node currently at index `j`; `j == len`
    /// appends before the output jack. Gap centers sit halfway across each
    /// cable run.
    pub fn insertion_at(self, x: f32, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        ((x - (self.x0() - self.gap / 2.0)) / self.stride())
            .round()
            .clamp(0.0, len as f32) as usize
    }

    /// Content-space x of insertion gap `j`'s center line.
    pub fn gap_x(self, j: usize) -> f32 {
        self.x0() - self.gap / 2.0 + j as f32 * self.stride()
    }
}

/// Content width at the legacy unscaled board size, retained for layout tests
/// and for callers reasoning about the nominal geometry.
#[cfg(test)]
pub fn content_width(len: usize) -> f32 {
    Metrics::standard().content_width(len)
}

/// Insertion gap at the legacy unscaled board size.
#[cfg(test)]
pub fn insertion_at(x: f32, len: usize) -> usize {
    Metrics::standard().insertion_at(x, len)
}

/// Content-space x of insertion gap `j` at the legacy unscaled board size.
#[cfg(test)]
pub fn gap_x(j: usize) -> f32 {
    Metrics::standard().gap_x(j)
}

fn chain(s: &Studio, target: DeviceTarget) -> Option<&[Arc<DeviceSlot>]> {
    match target {
        DeviceTarget::Master => Some(s.song.doc().master().devices()),
        DeviceTarget::Track(id) => Some(
            s.song
                .doc()
                .tracks()
                .iter()
                .find(|t| t.id() == id)?
                .devices(),
        ),
    }
}

const MENU_W: f32 = 176.0;
const MENU_ROW: f32 = 28.0;
const MENU_SEP: f32 = 9.0;
const MENU_PAD: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuAction {
    ToggleEnabled,
    MoveLeft,
    MoveRight,
    Remove,
}

#[derive(Clone, Debug)]
struct MenuItem {
    key: &'static str,
    label: String,
    enabled: bool,
    action: MenuAction,
}

#[derive(Clone, Debug)]
enum MenuEntry {
    Item(MenuItem),
    Separator,
}

fn menu_entries(s: &Studio, menu: Popup, locked: bool) -> Vec<MenuEntry> {
    let Some(slots) = chain(s, menu.target) else {
        return Vec::new();
    };
    let Some((index, slot)) = slots
        .iter()
        .enumerate()
        .find(|(_, slot)| slot.id() == menu.device)
    else {
        return Vec::new();
    };
    let editable = !locked && matches!(slot.kind(), DeviceKind::Builtin(_));
    vec![
        MenuEntry::Item(MenuItem {
            key: "board-menu-bypass",
            label: if slot.enabled() { "Bypass" } else { "Enable" }.to_owned(),
            enabled: editable,
            action: MenuAction::ToggleEnabled,
        }),
        MenuEntry::Item(MenuItem {
            key: "board-menu-left",
            label: "Move left".to_owned(),
            enabled: editable && index > 0,
            action: MenuAction::MoveLeft,
        }),
        MenuEntry::Item(MenuItem {
            key: "board-menu-right",
            label: "Move right".to_owned(),
            enabled: editable && index + 1 < slots.len(),
            action: MenuAction::MoveRight,
        }),
        MenuEntry::Separator,
        MenuEntry::Item(MenuItem {
            key: "board-menu-remove",
            label: "Remove".to_owned(),
            enabled: editable,
            action: MenuAction::Remove,
        }),
    ]
}

fn menu_item_at(entries: &[MenuEntry], item_index: usize) -> Option<&MenuItem> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item(item) => Some(item),
            MenuEntry::Separator => None,
        })
        .nth(item_index)
}

fn enabled_menu_items(entries: &[MenuEntry]) -> Vec<usize> {
    let mut item_index = 0;
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            MenuEntry::Item(item) => {
                if item.enabled {
                    out.push(item_index);
                }
                item_index += 1;
            }
            MenuEntry::Separator => {}
        }
    }
    out
}

fn focus_menu_item(s: &mut Studio, tx: &mut rune::Tx, item_index: usize) {
    let Some(menu) = popup(s) else {
        return;
    };
    let entries = menu_entries(s, menu, false);
    let Some(item) = menu_item_at(&entries, item_index) else {
        return;
    };
    let key = item.key;
    if let Some(NodeMenu::Popup(menu)) = s.fx.board_menu.as_mut() {
        menu.hot = item_index;
    }
    tx.focus(key, true);
    tx.instant();
}

fn step_menu_focus(s: &mut Studio, tx: &mut rune::Tx, delta: isize, locked: bool) {
    let Some(menu) = popup(s) else {
        return;
    };
    let entries = menu_entries(s, menu, locked);
    let enabled = enabled_menu_items(&entries);
    if enabled.is_empty() {
        return;
    }
    let pos = enabled
        .iter()
        .position(|index| *index == menu.hot)
        .unwrap_or(0) as isize;
    let len = enabled.len() as isize;
    let next = enabled[(pos + delta).rem_euclid(len) as usize];
    focus_menu_item(s, tx, next);
}

fn focus_node_if_present(s: &Studio, tx: &mut rune::Tx, target: DeviceTarget, device: DeviceId) {
    if chain(s, target).is_some_and(|slots| slots.iter().any(|slot| slot.id() == device)) {
        tx.focus(format!("board-node-{device}"), true);
    }
}

fn dismiss_board_menu(s: &mut Studio, tx: &mut rune::Tx) {
    if let Some(menu) = popup(s) {
        s.fx.board_menu = None;
        focus_node_if_present(s, tx, menu.target, menu.device);
        tx.instant();
    }
}

fn toggle_enabled(s: &mut Studio, target: DeviceTarget, device: DeviceId) {
    if let Some(enabled) = chain(s, target)
        .and_then(|slots| slots.iter().find(|slot| slot.id() == device))
        .map(|slot| !slot.enabled())
    {
        s.run(|c| c.set_builtin_enabled(target, device, enabled));
    }
}

fn execute_menu_action(s: &mut Studio, tx: &mut rune::Tx, action: MenuAction) {
    let Some(menu) = popup(s) else {
        return;
    };
    s.fx.board_menu = None;
    match action {
        MenuAction::ToggleEnabled => {
            toggle_enabled(s, menu.target, menu.device);
            focus_node_if_present(s, tx, menu.target, menu.device);
        }
        MenuAction::MoveLeft | MenuAction::MoveRight => {
            let index = chain(s, menu.target)
                .and_then(|slots| slots.iter().position(|slot| slot.id() == menu.device));
            if let Some(index) = index {
                let gap = if action == MenuAction::MoveLeft {
                    index.saturating_sub(1)
                } else {
                    index + 2
                };
                reorder(s, menu.target, menu.device, gap);
            }
            focus_node_if_present(s, tx, menu.target, menu.device);
        }
        MenuAction::Remove => {
            // Removing the invoking row destroys the menu's focus return
            // target. Choose the neighboring pedal before the edit so keyboard
            // focus lands on the device that slides into the removed slot.
            let fallback = chain(s, menu.target).and_then(|slots| {
                slots
                    .iter()
                    .position(|slot| slot.id() == menu.device)
                    .and_then(|index| {
                        slots
                            .get(index + 1)
                            .or_else(|| index.checked_sub(1).and_then(|i| slots.get(i)))
                            .map(|slot| slot.id())
                    })
            });
            s.run(|c| c.remove_builtin(menu.target, menu.device));
            if chain(s, menu.target)
                .is_some_and(|slots| slots.iter().all(|slot| slot.id() != menu.device))
            {
                s.fx.select(fallback);
            }
            if let Some(fallback) = fallback {
                focus_node_if_present(s, tx, menu.target, fallback);
            }
        }
    }
    tx.instant();
}

fn activate_menu_item(s: &mut Studio, tx: &mut rune::Tx, locked: bool) {
    let Some(menu) = popup(s) else {
        return;
    };
    let entries = menu_entries(s, menu, locked);
    let action = menu_item_at(&entries, menu.hot)
        .filter(|item| item.enabled)
        .map(|item| item.action);
    if let Some(action) = action {
        execute_menu_action(s, tx, action);
    }
}

fn menu_row(t: Tokens, item: &MenuItem, y: f32, hot: bool) -> El {
    let label = item.label.clone();
    let action = item.action;
    let mut row = el()
        .key(item.key)
        .role("menuitem")
        .label(label.clone())
        .size(MENU_W - 2.0 * MENU_PAD, MENU_ROW)
        .absolute(MENU_PAD, y)
        .radius(6.0)
        .fill(if hot {
            t.stroke
        } else {
            Color::BLACK.alpha(0.0)
        })
        .hover_fill(t.stroke)
        .child(
            text(label)
                .font(CAPTION)
                .color(if item.enabled { t.text } else { t.secondary })
                .absolute(10.0, 7.0),
        );
    if item.enabled {
        row = row.focusable(true).focus_ring(2.0, 1.0, t.text).on_press(
            move |s: &mut Studio, tx: &mut rune::Tx| {
                execute_menu_action(s, tx, action);
            },
        );
    } else {
        row = row.disabled(true);
    }
    row
}

fn menu_height(entries: &[MenuEntry]) -> f32 {
    MENU_PAD
        + entries
            .iter()
            .map(|entry| match entry {
                MenuEntry::Item(_) => MENU_ROW,
                MenuEntry::Separator => MENU_SEP,
            })
            .sum::<f32>()
        + MENU_PAD
}

/// Menu layer for the rack. The scrim light-dismisses presses inside the rack;
/// the popup itself carries roving arrow/Enter keyboard interaction in the same
/// shape as the application menus, but is intentionally small enough not to
/// need scrolling.
pub(super) fn menu_overlay(
    s: &Studio,
    t: Tokens,
    board_origin: [f32; 2],
    w: f32,
    h: f32,
    locked: bool,
) -> El {
    let Some(menu) = popup(s) else {
        return el();
    };
    let entries = menu_entries(s, menu, locked);
    if entries.is_empty() {
        return el();
    }
    let height = menu_height(&entries);
    let x = (board_origin[0] + menu.anchor[0]).clamp(4.0, (w - MENU_W - 4.0).max(4.0));
    let y = (board_origin[1] + menu.anchor[1] + 5.0).clamp(4.0, (h - height - 4.0).max(4.0));

    let scrim = el()
        .key("board-menu-scrim")
        .role("none")
        .absolute(0.0, 0.0)
        .size(w, h)
        .hover_passes_below()
        .press_on_down()
        .on_press(|s: &mut Studio, tx: &mut rune::Tx| {
            dismiss_board_menu(s, tx);
        })
        .on_secondary_press(|s: &mut Studio, _, tx: &mut rune::Tx| {
            dismiss_board_menu(s, tx);
        })
        .on_wheel(|s: &mut Studio, _, tx: &mut rune::Tx| {
            dismiss_board_menu(s, tx);
            true
        });

    let mut popup = el()
        .key("board-menu-popup")
        .role("menu")
        .label("Pedal menu")
        .absolute(x, y)
        .size(MENU_W, height)
        .fill(t.panel)
        .radius(8.0)
        .border(1.0, t.stroke)
        .clip_rounded(8.0)
        .shadow(7.0, 20.0, Color::BLACK.alpha(0.48))
        .on_press(|_: &mut Studio, _: &mut rune::Tx| {})
        .on_secondary_press(|_: &mut Studio, _, _: &mut rune::Tx| {})
        .on_escape(|s: &mut Studio, tx: &mut rune::Tx| {
            dismiss_board_menu(s, tx);
        })
        .key_layer(move |s: &mut Studio, ev, tx: &mut rune::Tx| {
            if ev.mods.cmd || ev.mods.alt {
                return false;
            }
            match ev.key {
                Key::Down => {
                    step_menu_focus(s, tx, 1, locked);
                    true
                }
                Key::Up => {
                    step_menu_focus(s, tx, -1, locked);
                    true
                }
                Key::Home => {
                    let Some(menu) = popup(s) else {
                        return true;
                    };
                    let entries = menu_entries(s, menu, false);
                    if let Some(first) = enabled_menu_items(&entries).first().copied() {
                        focus_menu_item(s, tx, first);
                    }
                    true
                }
                Key::End => {
                    let Some(menu) = popup(s) else {
                        return true;
                    };
                    let entries = menu_entries(s, menu, false);
                    if let Some(last) = enabled_menu_items(&entries).last().copied() {
                        focus_menu_item(s, tx, last);
                    }
                    true
                }
                Key::Enter => {
                    activate_menu_item(s, tx, locked);
                    true
                }
                Key::Text(ref key) if key == " " => {
                    activate_menu_item(s, tx, locked);
                    true
                }
                _ => false,
            }
        });

    let mut row_y = MENU_PAD;
    let mut item_index = 0;
    for entry in &entries {
        match entry {
            MenuEntry::Item(item) => {
                popup = popup.child(menu_row(t, item, row_y, item_index == menu.hot));
                row_y += MENU_ROW;
                item_index += 1;
            }
            MenuEntry::Separator => {
                popup = popup.child(
                    el().size(MENU_W - 18.0, 1.0)
                        .absolute(9.0, row_y + 4.0)
                        .fill(t.stroke)
                        .a11y_hidden(),
                );
                row_y += MENU_SEP;
            }
        }
    }

    el().key("board-menu-layer")
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(scrim)
        .child(popup)
}

/// Cubic bezier patch cable from `(x1, y)` to `(x2, y)`, sampled as a point
/// series. Control points sit partway along the run and `sag` below the jack
/// line, so the cable leaves each plug nearly straight, dips through the
/// belly, and rises back into the far plug: the classic patch-cable droop.
#[cfg(not(feature = "workspace-experimental"))]
fn cable_points(x1: f32, x2: f32, y: f32, sag: f32) -> Vec<[f32; 2]> {
    let dx = x2 - x1;
    let (c1x, c2x) = (x1 + dx * 0.35, x2 - dx * 0.35);
    let cy = y + sag;
    let mut points = Vec::with_capacity(17);
    for i in 0..=16 {
        let t = i as f32 / 16.0;
        let u = 1.0 - t;
        let bx = u * u * u * x1 + 3.0 * u * u * t * c1x + 3.0 * u * t * t * c2x + t * t * t * x2;
        let by = u * u * u * y + 3.0 * u * u * t * cy + 3.0 * u * t * t * cy + t * t * t * y;
        points.push([bx, by]);
    }
    points
}

#[cfg(not(feature = "workspace-experimental"))]
fn shifted(points: &[[f32; 2]], dx: f32, dy: f32) -> Vec<[f32; 2]> {
    points.iter().map(|[x, y]| [x + dx, y + dy]).collect()
}

/// One cable span. Four narrow vector passes give the jacket physical weight:
/// a cast shadow below, a dark casing edge, the colored rubber core, and a
/// restrained top highlight. The plugs are short horizontal metal barrels
/// rather than abstract dots, so the cable reads as hardware at window scale.
#[cfg(not(feature = "workspace-experimental"))]
fn cable(shape: Shape, x1: f32, x2: f32, y: f32, jacket: Color, scale: f32) -> Shape {
    let k = scale.sqrt();
    let sag = ((x2 - x1) * 0.55).clamp(9.0 * scale, 24.0 * scale);
    let points = cable_points(x1, x2, y, sag);
    let casing = dark(jacket, 0.62);
    let shape = shape
        .stroke_with(
            shifted(&points, 0.9 * k, 2.4 * k),
            false,
            7.2 * k,
            LineCap::Round,
            Color::BLACK.alpha(0.30),
        )
        .stroke_with(points.clone(), false, 6.3 * k, LineCap::Round, casing)
        .stroke_with(points.clone(), false, 3.9 * k, LineCap::Round, jacket)
        .stroke_with(
            shifted(&points, 0.0, -1.05 * k),
            false,
            1.05 * k,
            LineCap::Round,
            light(jacket, 0.38).alpha(0.36),
        );
    let mut out = shape;
    for cx in [x1, x2] {
        let (w, h) = (11.0 * k, 7.8 * k);
        out = out
            .rounded_rect(
                [cx - w / 2.0 + 0.6 * k, y - h / 2.0 + 1.0 * k, w, h],
                h / 2.0,
                Color::BLACK.alpha(0.34),
            )
            .rounded_rect(
                [cx - w / 2.0, y - h / 2.0, w, h],
                h / 2.0,
                dark(Color::srgb(0x8d9299), 0.20),
            )
            .rounded_rect(
                [cx - 3.8 * k, y - 2.7 * k, 7.6 * k, 5.4 * k],
                2.7 * k,
                Color::srgb(0x9aa0a6),
            )
            .rounded_rect(
                [cx - 3.4 * k, y - 2.3 * k, 6.8 * k, 1.5 * k],
                0.75 * k,
                Color::WHITE.alpha(0.18),
            );
    }
    out
}

/// A panel jack: metal ring with a dark center hole.
#[cfg(not(feature = "workspace-experimental"))]
fn jack(shape: Shape, cx: f32, cy: f32, scale: f32) -> Shape {
    let k = scale.sqrt();
    shape
        .rounded_rect(
            [cx - 5.2 * k, cy - 5.2 * k, 10.4 * k, 10.4 * k],
            5.2 * k,
            Color::srgb(0x565b63),
        )
        .rounded_rect(
            [cx - 5.2 * k, cy - 5.2 * k, 10.4 * k, 4.0 * k],
            2.0 * k,
            Color::WHITE.alpha(0.10),
        )
        .rounded_rect(
            [cx - 2.4 * k, cy - 2.4 * k, 4.8 * k, 4.8 * k],
            2.4 * k,
            Color::BLACK.alpha(0.85),
        )
}

/// The board strip for one chain. `w`/`h` is the panel size the devices view
/// grants it: a full-width top strip on the tall page, a full-height left
/// column in the compact bottom slot.
#[cfg(not(feature = "workspace-experimental"))]
pub fn view(
    s: &Studio,
    t: Tokens,
    target: DeviceTarget,
    slots: &[Arc<DeviceSlot>],
    locked: bool,
    w: f32,
    h: f32,
) -> El {
    let len = slots.len();
    // Very short compact strips cannot afford the full caption row. The
    // caption compresses first; the node scale below handles the rest.
    let caption_h = if h < 88.0 { 17.0 } else { 24.0 };
    let strip_h = (h - caption_h).max(34.0);
    let m = Metrics::for_strip(strip_h);
    let content_w = m.content_width(len).max(w - 2.0);
    // Node row vertically centered, nudged up so the sagging cables have room
    // to droop below the jack line without touching the strip floor.
    let node_y = ((strip_h - m.node_h) / 2.0 - 5.0 * m.scale).max(3.0);
    let jack_y = node_y + m.node_h / 2.0;

    // ── Cables and jacks, one vector pass behind the nodes ────────────────
    let mut wires = Shape::new();
    // Pedalboard rails: two dark strips the pedals sit on.
    let rail_y = node_y + m.node_h + 7.0 * m.scale;
    wires = wires
        .rounded_rect(
            [4.0, node_y - 4.0 * m.scale, content_w - 8.0, 3.0 * m.scale],
            1.5 * m.scale,
            Color::BLACK.alpha(0.30),
        )
        .rounded_rect(
            [4.0, rail_y, content_w - 8.0, 3.0 * m.scale],
            1.5 * m.scale,
            Color::BLACK.alpha(0.30),
        );
    let in_x = m.pad;
    wires = jack(wires, in_x, jack_y, m.scale);
    let out_x = if len == 0 {
        m.pad + m.empty_run()
    } else {
        m.x0() + (len - 1) as f32 * m.stride() + m.node_w + m.run_out
    };
    wires = jack(wires, out_x, jack_y, m.scale);
    if len == 0 {
        wires = cable(wires, in_x, out_x, jack_y, Color::srgb(0x3a3f47), m.scale);
    } else {
        wires = cable(wires, in_x, m.x0(), jack_y, Color::srgb(0x3a3f47), m.scale);
        for (i, slot) in slots.iter().enumerate() {
            let x = m.x0() + i as f32 * m.stride();
            wires = jack(wires, x, jack_y, m.scale);
            wires = jack(wires, x + m.node_w, jack_y, m.scale);
            let jacket = match slot.kind() {
                DeviceKind::Builtin(kind) => {
                    let c = pedal_colors(*kind);
                    dark(c.accent, 0.30)
                }
                DeviceKind::Clap { .. } => Color::srgb(0x555c6e),
            };
            let dimmed = !slot.enabled();
            let jacket = if dimmed { dark(jacket, 0.45) } else { jacket };
            if i + 1 < len {
                wires = cable(wires, x + m.node_w, x + m.stride(), jack_y, jacket, m.scale);
            } else {
                wires = cable(wires, x + m.node_w, out_x, jack_y, jacket, m.scale);
            }
        }
    }

    let mut content = el().key("fx-board-content").size(content_w, strip_h).child(
        canvas(wires.view_box(content_w, strip_h))
            .size(content_w, strip_h)
            .absolute(0.0, 0.0),
    );

    // Cables sag below the jack line. Keep the label above the full jack,
    // including at minimum scale where its radius shrinks more slowly.
    let label_h = (12. * m.scale).max(9.2);
    let label_y = (jack_y - 7. * m.scale.sqrt() - label_h).max(0.);
    for (cx, name) in [(in_x, "IN"), (out_x, "OUT")] {
        content = content.child(
            el().size(2. * m.pad, label_h)
                .absolute(cx - m.pad, label_y)
                .center()
                .a11y_hidden()
                .child(text(name).font(micro(m.scale)).color(t.secondary)),
        );
    }

    if len == 0 {
        let empty_w = content_w.min(w - 8.0);
        let empty_text = if locked {
            "Frozen track".to_owned()
        } else {
            "Empty chain   ·   click or drag an add-to-chain device".to_owned()
        };
        content = content.child(
            el().size(empty_w, strip_h)
                .absolute(0.0, 0.0)
                .center()
                .child(
                    text(empty_text.clone())
                        .key("board-empty-hint")
                        .font(CAPTION)
                        .color(t.secondary)
                        // Centering an over-wide child lets it spill past both
                        // edges of the narrow compact column. Elide inside the
                        // column instead; the full line stays one hover away.
                        .truncate()
                        .help_when_truncated(empty_text),
                ),
        );
    }

    // ── Nodes ─────────────────────────────────────────────────────────────
    for (i, slot) in slots.iter().enumerate() {
        let x = m.x0() + i as f32 * m.stride();
        content = content.child(node(
            s, t, target, slot, i, len, locked, x, node_y, caption_h, m,
        ));
    }

    let strip = Strip {
        w,
        caption_h,
        strip_h,
        content_w,
        node_y,
        m,
    };
    el().key("fx-board")
        .role("group")
        .label("Signal chain pedalboard")
        .size(w, h)
        .fill(t.panel)
        .radius(t.panel_radius)
        .child(
            text(format!("SIGNAL CHAIN    /    {len}"))
                .font(LABEL)
                .color(t.secondary)
                .absolute(14.0, 5.0),
        )
        .child(strip.mount(content, s, t, target, slots, locked))
}

fn insert(s: &mut Studio, target: DeviceTarget, index: usize, kind: BuiltinKind) {
    let mut added = None;
    s.run(|c| {
        added = Some(c.insert_builtin(target, index, kind)?);
        Ok(())
    });
    if added.is_some() {
        s.fx.select(added);
    }
}

/// A gap past the dragged node closes up by one when that node is removed.
fn destination(index: usize, gap: usize) -> usize {
    if gap > index { gap - 1 } else { gap }
}

/// All board moves use the same pre-removal gap and one controller edit.
/// Check ownership here: move_builtin also supports cross-chain moves.
fn reorder(s: &mut Studio, target: DeviceTarget, device: DeviceId, gap: usize) {
    let Some(slots) = chain(s, target) else {
        return;
    };
    let Some(index) = slots
        .iter()
        .position(|slot| slot.id() == device && matches!(slot.kind(), DeviceKind::Builtin(_)))
    else {
        return;
    };
    let to = destination(index, gap);
    if gap > slots.len() || to == index {
        return;
    }
    s.run(|c| c.move_builtin(target, device, to));
    #[cfg(feature = "workspace-experimental")]
    if chain(s, target)
        .and_then(|slots| slots.get(to))
        .is_some_and(|slot| slot.id() == device)
    {
        s.fx.select(Some(device));
    }
}

struct Strip {
    w: f32,
    caption_h: f32,
    strip_h: f32,
    content_w: f32,
    node_y: f32,
    m: Metrics,
}

impl Strip {
    fn mount(
        self,
        mut content: El,
        s: &Studio,
        t: Tokens,
        target: DeviceTarget,
        slots: &[Arc<DeviceSlot>],
        locked: bool,
    ) -> El {
        let Self {
            w,
            caption_h,
            strip_h,
            content_w,
            node_y,
            m,
        } = self;
        let len = slots.len();
        // Reveal the output terminator as well as the last device on append.
        if let Some(last) = slots.last() {
            content = content.child(
                el().key(format!("board-chain-end-{}", last.id()))
                    .size(1.0, strip_h)
                    .absolute(content_w - 1.0, 0.0)
                    .a11y_hidden(),
            );
        }
        // The workspace's empty state highlights the whole drop surface instead.
        let insertion = s.fx.insertion;
        #[cfg(feature = "workspace-experimental")]
        let insertion = insertion.or_else(|| rail::chosen_gap(s, target, locked));
        if let Some(j) = insertion
            .filter(|j| *j <= len && (len > 0 || !cfg!(feature = "workspace-experimental")))
        {
            let bx = m.gap_x(j);
            content = content.child(
                el().key("board-insert")
                    .absolute(bx - 2.0, node_y - 6.0 * m.scale)
                    .size(4.0, m.node_h + 12.0 * m.scale)
                    .radius(2.0)
                    .fill(t.accent)
                    .shadow(0.0, 7.0, t.accent.alpha(0.65))
                    .frame_motion(Anim::INSTANT)
                    .transition(rune::Transition::none())
                    .a11y_hidden(),
            );
        }

        let scroll = s.fx.board_scroll.clone();
        let viewport = el()
            .key("fx-board-strip")
            .size(w - 2.0, strip_h)
            .absolute(1.0, caption_h)
            .scroll_x()
            .on_scroll_offset(move |pos| scroll.set(pos.offset[0]));
        #[cfg(feature = "workspace-experimental")]
        let viewport = rail::scroll(viewport, locked);
        viewport
            .accepts_payload(move |_s: &Studio, payload| {
                !locked && (payload.is::<DeviceDrag>() || payload.is::<LibraryDrag>())
            })
            .on_payload_hover(move |s: &mut Studio, hover, tx: &mut rune::Tx| {
                if hover.left() {
                    #[cfg(feature = "workspace-experimental")]
                    if matches!(s.fx.board_menu, Some(NodeMenu::Library(_))) {
                        s.fx.board_menu = None;
                    }
                    if s.fx.insertion.take().is_some() {
                        tx.instant();
                    }
                    return;
                }
                let Some(point) = hover.point() else {
                    return;
                };
                #[cfg(feature = "workspace-experimental")]
                if !rail::hover(s, target, hover, locked) {
                    s.fx.insertion = None;
                    return;
                }
                let len = chain(s, target).map_or(0, <[_]>::len);
                let j = m.insertion_at(point.x + s.fx.board_scroll.get(), len);
                if s.fx.insertion != Some(j) {
                    s.fx.insertion = Some(j);
                    tx.instant();
                }
            })
            .on_payload_drop_as(
                move |s: &mut Studio,
                      drag: &DeviceDrag,
                      point: rune::PointerEvent,
                      tx: &mut rune::Tx| {
                    s.fx.insertion = None;
                    let x = point.x + s.fx.board_scroll.get();
                    #[cfg(feature = "workspace-experimental")]
                    rail::release(s, target, drag, m, x, locked);
                    #[cfg(not(feature = "workspace-experimental"))]
                    reorder(s, target, drag.device, m.insertion_at(x, len));
                    tx.instant();
                },
            )
            .on_payload_drop_as(
                move |s: &mut Studio,
                      drag: &LibraryDrag,
                      point: rune::PointerEvent,
                      tx: &mut rune::Tx| {
                    s.fx.insertion = None;
                    #[cfg(feature = "workspace-experimental")]
                    if !matches!(s.fx.board_menu.take(), Some(NodeMenu::Library(binding)) if binding.current(s, target, locked)) {
                        return;
                    }
                    let len = chain(s, target).map_or(0, <[_]>::len);
                    let j = m.insertion_at(point.x + s.fx.board_scroll.get(), len);
                    insert(s, target, j, drag.kind);
                    tx.instant();
                },
            )
            .child(content)
    }
}

#[cfg(not(feature = "workspace-experimental"))]
#[allow(clippy::too_many_arguments)]
fn node(
    s: &Studio,
    t: Tokens,
    target: DeviceTarget,
    slot: &Arc<DeviceSlot>,
    i: usize,
    len: usize,
    locked: bool,
    x: f32,
    y: f32,
    strip_y: f32,
    m: Metrics,
) -> El {
    let k = m.scale;
    let id = slot.id();
    let enabled = slot.enabled();
    let selected = s.fx.device == Some(id);
    let dragging = s.fx.dragging == Some(id);
    let (name, colors, external) = match slot.kind() {
        DeviceKind::Builtin(kind) => (kind.label().to_owned(), pedal_colors(*kind), false),
        DeviceKind::Clap { plugin_name, .. } => {
            let enclosure = Color::srgb(0x23252e);
            (
                if plugin_name.is_empty() {
                    "External".to_owned()
                } else {
                    plugin_name.clone()
                },
                PedalColors {
                    enclosure,
                    edge: enclosure.mix(Color::BLACK, 0.48),
                    accent: Color::srgb(0x8f9bb5),
                    ink: Color::srgb(0xd7dae2),
                    metal: Color::srgb(0xa8adb0),
                },
                true,
            )
        }
    };
    let bypassed = !enabled;
    let (enclosure, top, bottom, ink) = if bypassed {
        (
            dark(colors.enclosure, 0.42),
            dark(colors.enclosure, 0.30),
            dark(colors.enclosure, 0.62),
            colors.ink.mix(colors.enclosure, 0.45),
        )
    } else {
        (
            colors.enclosure,
            light(colors.enclosure, 0.10),
            dark(colors.enclosure, 0.40),
            colors.ink,
        )
    };
    let led_color = if enabled {
        colors.accent
    } else {
        dark(colors.edge, 0.30)
    };
    let short: String = name.chars().take(if k < 0.75 { 8 } else { 13 }).collect();
    let mut face = el()
        .key(format!("board-node-{id}"))
        .role("button")
        .label(format!(
            "{name}, insert {} of {len}{}",
            i + 1,
            if bypassed { ", bypassed" } else { "" }
        ))
        .size(m.node_w, m.node_h)
        .absolute(x, y)
        .radius(8.0 * k)
        .fill(enclosure)
        .gradient(top, bottom)
        .border(
            if selected { 1.6 } else { 1.1 },
            if selected { t.accent } else { colors.edge },
        )
        .shadow(2.0 * k, 7.0 * k, Color::BLACK.alpha(0.40))
        // Position badge.
        .child(
            text(format!("{:02}", i + 1))
                .font(micro(k))
                .color(ink.alpha(0.55))
                .absolute(6.0 * k, 4.0 * k),
        )
        // LED.
        .child(
            el().size(7.0 * k, 7.0 * k)
                .absolute(m.node_w - 14.0 * k, 6.0 * k)
                .radius(3.5 * k)
                .fill(led_color)
                .shadow(
                    0.0,
                    if enabled { 8.0 * k } else { 0.0 },
                    colors.accent.alpha(if enabled { 0.8 } else { 0.0 }),
                )
                .a11y_hidden(),
        )
        // Name centered across the enclosure's waist.
        .child(
            el().size(m.node_w, 14.0 * k)
                .absolute(0.0, 24.0 * k)
                .center()
                .a11y_hidden()
                .child(text(short).font(micro(k)).color(ink).max_lines(1)),
        )
        // Footswitch dot.
        .child(
            el().size(10.0 * k, 10.0 * k)
                .absolute(m.node_w / 2.0 - 5.0 * k, m.node_h - 16.0 * k)
                .radius(5.0 * k)
                .fill(if bypassed {
                    dark(colors.metal, 0.30)
                } else {
                    light(colors.metal, 0.08)
                })
                .border(0.9, Color::BLACK.alpha(0.55))
                .a11y_hidden(),
        );
    if bypassed {
        // The darkened enclosure and dead LED read as a powered-down pedal at
        // full scale, but shrink to noise in the compact rack. The OFF tag is
        // the compact chain's unmissable bypass state, mirroring the CLAP
        // badge's enclosure-corner idiom on the opposite corner.
        face = face.child(
            el().key(format!("board-node-off-{id}"))
                .size(22.0 * k, 9.5 * k)
                .absolute(5.0 * k, m.node_h - 15.5 * k)
                .radius(2.5 * k)
                .fill(Color::BLACK.alpha(0.48))
                .center()
                .a11y_hidden()
                .child(
                    text("OFF")
                        .font(TextStyle::new((7.0 * k).max(5.2), 800.0).lh((9.0 * k).max(6.2)))
                        .color(colors.accent.mix(Color::WHITE, 0.25)),
                ),
        );
    }
    if external {
        face = face.child(
            el().size(26.0 * k, 9.0 * k)
                .absolute(m.node_w - 32.0 * k, m.node_h - 15.0 * k)
                .radius(2.5 * k)
                .fill(Color::BLACK.alpha(0.35))
                .center()
                .a11y_hidden()
                .child(
                    text("CLAP")
                        .font(TextStyle::new((7.0 * k).max(5.2), 700.0).lh((9.0 * k).max(6.2)))
                        .color(colors.ink.alpha(0.7)),
                ),
        );
    }
    if dragging {
        face = face.child(
            el().size(m.node_w, m.node_h)
                .absolute(0.0, 0.0)
                .radius(8.0 * k)
                .fill(Color::BLACK.alpha(0.45))
                .a11y_hidden(),
        );
    }
    wire_node(
        face.hover_border(if selected { t.accent } else { colors.ink }),
        s,
        t,
        target,
        slot,
        locked,
        [x, y, strip_y],
        i + 1 == len,
    )
}

#[allow(clippy::too_many_arguments)]
fn wire_node(
    mut face: El,
    s: &Studio,
    t: Tokens,
    target: DeviceTarget,
    slot: &DeviceSlot,
    locked: bool,
    [x, y, strip_y]: [f32; 3],
    last: bool,
) -> El {
    let id = slot.id();
    let external = matches!(slot.kind(), DeviceKind::Clap { .. });
    face = face.focusable(true).focus_ring(2.0, 1.0, t.text).on_press(
        move |s: &mut Studio, tx: &mut rune::Tx| {
            s.fx.board_menu = None;
            s.fx.select(Some(id));
            tx.instant();
        },
    );
    if !locked && !external {
        face = face.on_secondary_press_local(move |s: &mut Studio, point, tx: &mut rune::Tx| {
            s.fx.select(Some(id));
            // `point` is local to the node, while the node itself is in the
            // scrolled content. Convert through content space into board-local
            // space; fx::view adds the rack-level board origin when it mounts
            // the menu above all rack panels.
            let anchor = [
                1.0 + x + point.x - s.fx.board_scroll.get(),
                strip_y + y + point.y,
            ];
            s.fx.board_menu = Some(NodeMenu::Popup(Popup {
                device: id,
                target,
                anchor,
                hot: 0,
            }));
            tx.focus("board-menu-bypass", true);
            tx.instant();
        });
    }
    if s.fx.reveal == Some(id) {
        // A freshly inserted or freshly clicked node is revealed once it has a
        // measured rect: mount-time scroll requests fire before layout knows
        // where the node is, so the reveal waits for the first layout pass.
        // At the chain end, reveal the invisible end marker instead of the
        // pedal itself; otherwise framework-minimal horizontal reveal stops
        // with the pedal flush right and hides the output cable and jack.
        let reveal_key = if last {
            format!("board-chain-end-{id}")
        } else {
            format!("board-node-{id}")
        };
        face = face.on_layout_tx(move |s: &mut Studio, _, tx: &mut rune::Tx| {
            if s.fx.reveal == Some(id) {
                s.fx.reveal = None;
                tx.scroll_into_view_in("fx-board-strip", reveal_key.clone());
            }
        });
    }
    if !locked && !external {
        face = face
            .drag_payload(DeviceDrag {
                device: id,
                #[cfg(feature = "workspace-experimental")]
                source: rail::Binding::new(s, target),
            })
            .on_payload_drag_start(move |s: &mut Studio, _, tx: &mut rune::Tx| {
                s.fx.board_menu = None;
                s.fx.dragging = Some(id);
                tx.instant();
            })
            .on_payload_drag_end(move |s: &mut Studio, _, tx: &mut rune::Tx| {
                s.fx.dragging = None;
                s.fx.insertion = None;
                tx.instant();
            });
    }
    face
}

#[cfg(test)]
mod tests {
    use rizz_core::{BuiltinKind, DeviceKind};
    use rune::{Cx, Env, Key, KeyEvent, Mods, Runtime};

    use super::*;
    use crate::score::Score;

    fn page_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let score = Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(score),
            |s, _: &mut Cx<Studio>| crate::fx::view(s, 1100., 760.),
            (1100., 760.),
            Env::new(true, 1.),
        ))
    }

    fn compact_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let score = Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(score),
            |s, _: &mut Cx<Studio>| crate::fx::view(s, 1100., 430.),
            (1100., 430.),
            Env::new(true, 1.),
        ))
    }

    fn ids(rt: &Runtime<Studio>) -> Vec<DeviceId> {
        rt.state.song.doc().tracks()[1]
            .devices()
            .iter()
            .map(|d| d.id())
            .collect()
    }

    fn escape(rt: &mut Runtime<Studio>) {
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
    }

    /// Geometry: gap indices snap to the cable-run centers, boundaries fall
    /// halfway across each node.

    #[test]
    fn insertion_index_geometry() {
        assert_eq!(insertion_at(0.0, 3), 0);
        assert_eq!(insertion_at(gap_x(0), 3), 0);
        assert_eq!(insertion_at(gap_x(1), 3), 1);
        assert_eq!(insertion_at(gap_x(3), 3), 3);
        assert_eq!(insertion_at(gap_x(3) + 400.0, 3), 3);
        // Node centers sit exactly between their two neighboring gaps.
        let center = X0 + NODE_W / 2.0;
        assert!((center - (gap_x(0) + gap_x(1)) / 2.0).abs() < 0.01);
        assert_eq!(insertion_at(9999.0, 0), 0);
        assert_eq!(insertion_at(-50.0, 2), 0);
        assert_eq!(Metrics::standard().stride(), STRIDE);
        assert!(content_width(3) > content_width(2));
    }

    #[test]
    fn compact_bypassed_node_carries_a_clear_off_badge() -> anyhow::Result<()> {
        let mut rt = compact_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-saturation");
        rt.click("fx-add-delay");
        let original = ids(&rt);
        let a = original[0];
        assert!(
            rt.elements()
                .into_iter()
                .all(|e| e.key.as_deref() != Some(format!("board-node-off-{a}").as_str())),
            "enabled node has no off badge"
        );
        right_click(&mut rt, &format!("board-node-{a}"));
        rt.click("board-menu-bypass");
        rt.frame(1.0 / 60.0);
        assert!(
            rt.elements()
                .into_iter()
                .any(|e| e.key.as_deref() == Some(format!("board-node-off-{a}").as_str())),
            "bypassed compact node carries a clear off badge"
        );
        right_click(&mut rt, &format!("board-node-{a}"));
        rt.click("board-menu-bypass");
        rt.frame(1.0 / 60.0);
        assert!(
            rt.elements()
                .into_iter()
                .all(|e| e.key.as_deref() != Some(format!("board-node-off-{a}").as_str())),
            "re-enabled node drops the badge"
        );
        Ok(())
    }

    #[test]
    fn selection_identity_follows_reorder_through_undo_and_redo() -> anyhow::Result<()> {
        let mut rt = page_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-saturation");
        rt.click("fx-add-delay");
        rt.click("fx-add-filter");
        let original = ids(&rt);
        let (a, b, c) = (original[0], original[1], original[2]);
        rt.click(&format!("board-node-{b}"));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.fx.device, Some(b), "click selects the pedal");

        // Menu reorder: selection tracks the device, never the index.
        right_click(&mut rt, &format!("board-node-{b}"));
        rt.click("board-menu-right");
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), vec![a, c, b]);
        assert_eq!(rt.state.fx.device, Some(b), "menu reorder keeps selection");
        assert!(rt.state.song.ctl.undo()?, "undo applies");
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), original, "undo restores the order");
        assert_eq!(
            rt.state.fx.device,
            Some(b),
            "undo keeps the device selection"
        );
        assert!(rt.state.song.ctl.redo()?, "redo applies");
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), vec![a, c, b]);
        assert_eq!(
            rt.state.fx.device,
            Some(b),
            "redo keeps the device selection"
        );

        // Inspector button reorder: same identity through undo.
        rt.click("fx-down");
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), vec![a, c, b], "already last: down is inert");
        rt.click("fx-up");
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), vec![a, b, c], "up reorders once");
        assert_eq!(
            rt.state.fx.device,
            Some(b),
            "button reorder keeps selection"
        );
        assert!(rt.state.song.ctl.undo()?, "undo applies");
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.fx.device,
            Some(b),
            "undo again keeps the selection"
        );
        Ok(())
    }

    #[test]
    fn compact_metrics_scale_the_whole_pedal_miniature() {
        assert_eq!(scale_for_strip(120.0), 1.0);
        let m = Metrics::for_strip(52.0);
        assert_eq!(m.scale, MIN_SCALE);
        assert!(m.node_w >= 55.0 && m.node_w < 56.5, "width {}", m.node_w);
        assert!(m.node_h < 37.0, "height {}", m.node_h);
        assert!(m.content_width(3) < content_width(3));
        // Drop targeting uses the same scaled coordinate system: every gap
        // still resolves exactly at its own cable-run center.
        for j in 0..=3 {
            assert_eq!(m.insertion_at(m.gap_x(j), 3), j);
        }
    }

    #[test]
    fn minimum_height_compact_board_contains_the_node_vertically() -> anyhow::Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let score = Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(score),
            |s, _: &mut Cx<Studio>| crate::fx::view(s, 1100., 114.),
            (1100., 114.),
            Env::new(true, 1.),
        );
        rt.click("fx-next-track");
        // At this extreme height even the first library rows are necessarily
        // clipped by the compact rack; insert through the same document edit
        // the tile would run so this test isolates the board's own layout.
        let target = DeviceTarget::Track(rt.state.song.doc().tracks()[1].id());
        rt.state.run(|c| {
            c.insert_builtin(target, 0, BuiltinKind::Chorus)?;
            Ok(())
        });
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        let id = ids(&rt)[0];
        let elements = rt.elements();
        let strip = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("fx-board-strip"))
            .map(|e| e.rect)
            .unwrap();
        let node_key = format!("board-node-{id}");
        let node = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(node_key.as_str()))
            .map(|e| e.rect)
            .unwrap_or_else(|| {
                panic!(
                    "missing {node_key}; keys {:?}",
                    elements
                        .iter()
                        .filter_map(|e| e.key.as_deref().map(str::to_owned))
                        .collect::<Vec<_>>()
                )
            });
        assert!(
            node[1] >= strip[1] - 0.5,
            "node top {} strip top {strip:?}",
            node[1]
        );
        assert!(
            node[1] + node[3] <= strip[1] + strip[3] + 0.5,
            "node {node:?} strip {strip:?}"
        );
        assert!(node[3] < 42.0, "compact node height {}", node[3]);
        Ok(())
    }

    #[test]
    fn click_selects_drag_reorders_undoably_and_escape_cancels() -> anyhow::Result<()> {
        let mut rt = page_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-saturation");
        rt.click("fx-add-delay");
        rt.click("fx-add-filter");
        let original = ids(&rt);
        assert_eq!(original.len(), 3);
        let (a, b, c) = (original[0], original[1], original[2]);

        // The freshly added device is selected; clicking another node follows it.
        assert_eq!(rt.state.fx.device, Some(c));
        rt.click(&format!("board-node-{a}"));
        assert_eq!(rt.state.fx.device, Some(a));

        // Mid-drag the insertion feedback is live, then Escape restores nothing
        // because the document never changed.
        let (x, y) = rt.find(&format!("board-node-{a}")).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 40.0, y);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.is_app_dragging(),
            "node drag crosses the payload threshold"
        );
        assert_eq!(rt.state.fx.dragging, Some(a));
        assert!(rt.state.fx.insertion.is_some());
        assert!(rt.find("board-insert").is_some());
        escape(&mut rt);
        rt.frame(1.0 / 60.0);
        assert!(!rt.is_app_dragging());
        rt.pointer_up(x + 40.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), original, "escape leaves the chain untouched");
        assert_eq!(rt.state.fx.insertion, None);
        assert_eq!(rt.state.fx.dragging, None);
        assert!(rt.find("board-insert").is_none());

        // Drag node A past node B: dropping in the gap after B's seat is gap 2,
        // a final position of 1 after removal. The chain becomes [B, A, C].
        rt.pointer_down(x, y);
        rt.pointer_move(x + 60.0, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(x + 172.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.fx.insertion, Some(2));
        #[cfg(feature = "workspace-experimental")]
        assert_eq!(
            menu_label(&rt, "board-position").as_deref(),
            Some("Move 01 → 02")
        );
        rt.pointer_up(x + 172.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), vec![b, a, c], "notice: {}", rt.state.notice);
        assert_eq!(rt.state.fx.device, Some(a), "selection follows the device");

        // The whole reorder is exactly one undoable edit.
        let len_before = rt.state.song.ctl.undo_stack().undo_len();
        rt.state.run(|c| c.undo().map(|_| ()));
        rt.frame(1.0 / 60.0);
        assert_eq!(
            ids(&rt),
            original,
            "undo_len {len_before} -> {} notice: {}",
            rt.state.song.ctl.undo_stack().undo_len(),
            rt.state.notice
        );

        // Dragging a node back onto its own seat is a no-op, not an undo entry.
        // Let the undo's slide-home animation settle before re-reading positions.
        let undo_len = rt.state.song.ctl.undo_stack().undo_len();
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let (x, y) = rt.find(&format!("board-node-{a}")).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30.0, y);
        rt.pointer_up(x + 30.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), original);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_len);
        Ok(())
    }

    #[test]
    fn library_tile_drags_onto_the_board_at_the_pointed_gap() -> anyhow::Result<()> {
        let mut rt = page_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-saturation");
        rt.click("fx-add-delay");
        let before = ids(&rt);
        assert_eq!(before.len(), 2);

        // Drag the Filter tile into the gap before the first node.
        let (nx, ny) = rt.find(&format!("board-node-{}", before[0])).unwrap();
        let (tx, ty) = rt.find("fx-add-filter").unwrap();
        rt.pointer_down(tx, ty);
        rt.pointer_move(tx - 30.0, ty - 30.0);
        rt.frame(1.0 / 60.0);
        assert!(rt.is_app_dragging());
        rt.pointer_move(nx - 40.0, ny);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.fx.insertion, Some(0));
        rt.pointer_up(nx - 40.0, ny);
        rt.frame(1.0 / 60.0);
        let after = ids(&rt);
        assert_eq!(after.len(), 3);
        assert_eq!(after[1..], before[..]);
        let inserted = after[0];
        assert_eq!(
            rt.state.fx.device,
            Some(inserted),
            "insert selects the new device"
        );
        let slot = &rt.state.song.doc().tracks()[1].devices()[0];
        assert_eq!(slot.kind(), &DeviceKind::Builtin(BuiltinKind::Filter));

        // Releasing a library drag outside the board inserts nothing.
        let (tx, ty) = rt.find("fx-add-reverb").unwrap();
        rt.pointer_down(tx, ty);
        rt.pointer_move(tx - 20.0, ty - 20.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(tx - 20.0, ty - 20.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt).len(), 3, "dropping off-target is a cancel");
        Ok(())
    }

    fn right_click(rt: &mut Runtime<Studio>, key: &str) {
        let (x, y) = rt.find(key).expect("board node is visible");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    fn menu_label(rt: &Runtime<Studio>, key: &str) -> Option<String> {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.label.clone())
    }

    fn menu_disabled(rt: &Runtime<Studio>, key: &str) -> bool {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .is_some_and(|e| e.disabled)
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn empty_action_and_inline_bypass_are_separate_undoable_edits() -> anyhow::Result<()> {
        let mut rt = page_runtime()?;
        rt.click("fx-next-track");
        let base = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("board-add-builtin.equalizer");
        let eq = ids(&rt)[0];
        assert_eq!(rt.state.fx.device, Some(eq));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), base + 1);
        assert!(rt.find("board-empty-hint").is_none());
        let key = format!("board-node-{eq}");
        assert!(menu_label(&rt, &key).unwrap().contains("8 bands on"));
        rt.click("fx-add-filter");
        let filter = ids(&rt)[1];
        rt.click(&format!("board-toggle-{eq}"));
        rt.frame(0.016);
        assert_eq!(
            rt.state.fx.device,
            Some(filter),
            "bypass leaves inspector alone"
        );
        assert!(menu_label(&rt, &key).unwrap().contains("bypassed"));
        assert!(!rt.state.song.doc().tracks()[1].devices()[0].enabled());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), base + 3);
        assert!(rt.state.song.ctl.undo()?);
        assert!(rt.state.song.doc().tracks()[1].devices()[0].enabled());
        assert_eq!(ids(&rt), [eq, filter]);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn summaries_follow_parameter_edits_and_inspector_key_assignment() -> anyhow::Result<()> {
        let mut rt = page_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-filter");
        let filter = ids(&rt)[0];
        let target = DeviceTarget::Track(rt.state.song.doc().tracks()[1].id());
        rt.state
            .song
            .ctl
            .set_builtin_param(target, filter, "freq_hz", 800.)?;
        rt.invalidate();
        rt.frame(0.016);
        assert!(
            menu_label(&rt, &format!("board-node-{filter}"))
                .unwrap()
                .contains("Freq 800 Hz")
        );

        rt.click("fx-add-compressor");
        let comp = ids(&rt)[1];
        let node = format!("board-node-{comp}");
        let source = rt.state.song.doc().tracks()[0].id();
        let name = rt.state.song.doc().tracks()[0].name().to_owned();
        let before = menu_label(&rt, &node).unwrap();
        assert!(before.contains("Thresh"));
        rt.click(&format!("fx-key-{comp}"));
        rt.click(&format!("fx-key-source-{comp}-{source}"));
        assert!(
            menu_label(&rt, &node)
                .unwrap()
                .contains(&format!("Key 01 · {name}"))
        );
        rt.click(&format!("fx-key-{comp}"));
        rt.click(&format!("fx-key-disconnect-{comp}"));
        assert_eq!(menu_label(&rt, &node), Some(before));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_navigation_reveals_the_previous_insert_without_editing() -> anyhow::Result<()> {
        let mut rt = compact_runtime()?;
        rt.click("fx-next-track");
        for key in ["fx-add-filter", "fx-add-delay", "fx-add-reverb"] {
            rt.click(key);
        }
        let devices = ids(&rt);
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        rt.settle_all();
        rt.frame(0.016);
        assert!(menu_disabled(&rt, "board-next"));
        rt.click("board-prev");
        rt.click("board-prev");
        rt.settle_all();
        rt.frame(0.016);
        assert_eq!(rt.state.fx.device, Some(devices[0]));
        assert!(menu_disabled(&rt, "board-prev"));
        assert!(rt.find(&format!("board-node-{}", devices[0])).is_some());
        assert_eq!(ids(&rt), devices);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
        Ok(())
    }

    fn key_tap(rt: &mut Runtime<Studio>, key: Key) {
        let ev = KeyEvent {
            key,
            mods: Mods::default(),
        };
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(1.0 / 60.0);
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_gap_keys_reveal_cancel_and_reorder_bypassed_slot_once() -> anyhow::Result<()> {
        let mut rt = compact_runtime()?;
        rt.click("fx-next-track");
        for key in ["fx-add-filter", "fx-add-delay", "fx-add-reverb"] {
            rt.click(key);
        }
        rt.settle_all();
        let original = ids(&rt);
        let last = original[2];
        let node = format!("board-node-{last}");
        rt.click(&format!("board-toggle-{last}"));
        rt.settle_all();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let [x, y, w, h] = rt.presented(rail::CHOOSER).unwrap().0;
        let [left, top, width, _] = rt.presented("fx-board-strip").unwrap().0;
        assert!(x >= left && x + w <= rt.presented("board-position").unwrap().0[0]);
        assert!(y + h <= top && w >= 48.);
        rt.update(|_, tx| tx.focus(node.clone(), true));
        rt.frame(0.016);
        key_tap(&mut rt, Key::Home);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some(rail::CHOOSER));
        let [marker, _, _, _] = rt.presented("board-insert").unwrap().0;
        assert!(marker >= left && marker + 4. <= left + width);
        assert_eq!(
            menu_label(&rt, "board-position").as_deref(),
            Some("Move 03 → 01")
        );
        key_tap(&mut rt, Key::Escape);
        rt.settle_all();
        assert!(rt.find("board-insert").is_none());
        assert_eq!(rt.presented_focus_key(), Some(node.as_str()));
        assert_eq!(ids(&rt), original);
        key_tap(&mut rt, Key::Home);
        key_tap(&mut rt, Key::Right);
        assert_eq!(
            menu_label(&rt, "board-position").as_deref(),
            Some("Move 03 → 02")
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        key_tap(&mut rt, Key::Enter);
        rt.settle_all();
        assert_eq!(ids(&rt), [original[0], last, original[1]]);
        assert_eq!(rt.state.fx.device, Some(last));
        assert!(!rt.state.song.doc().tracks()[1].devices()[1].enabled());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(ids(&rt), original);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn gap_confirmation_and_drop_reject_intervening_document_edits() -> anyhow::Result<()> {
        let mut rt = page_runtime()?;
        rt.click("fx-next-track");
        for key in ["fx-add-filter", "fx-add-delay", "fx-add-reverb"] {
            rt.click(key);
        }
        let original = ids(&rt);
        let target = DeviceTarget::Track(rt.state.song.doc().tracks()[1].id());
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click(rail::CHOOSER);
        key_tap(&mut rt, Key::Home);
        assert_eq!(rail::chosen_gap(&rt.state, target, false), Some(0));
        rt.state
            .song
            .ctl
            .set_builtin_enabled(target, original[1], false)?;
        rt.invalidate();
        rt.frame(0.016);
        key_tap(&mut rt, Key::Enter);
        assert_eq!(ids(&rt), original);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        for (key, enabled) in [
            (format!("board-node-{}", original[0]), true),
            ("fx-add-chorus".into(), false),
        ] {
            let (x, y) = rt.find(&key).unwrap();
            let (end, mid) = rt.find("wui-rack-board-gap-3").unwrap();
            rt.pointer_down(x, y);
            rt.pointer_move(x + 24., y);
            rt.frame(0.016);
            rt.pointer_move(end, mid);
            rt.frame(0.016);
            assert_eq!(rt.state.fx.insertion, Some(3));
            rt.state
                .song
                .ctl
                .set_builtin_enabled(target, original[1], enabled)?;
            rt.invalidate();
            rt.frame(0.016);
            rt.pointer_up(end, mid);
            rt.frame(0.016);
            assert_eq!(ids(&rt), original);
            assert_eq!(rt.state.fx.insertion, None);
        }
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 3);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_stationary_edge_scroll_retargets_drop_and_locked_release_refuses()
    -> anyhow::Result<()> {
        let mut rt = compact_runtime()?;
        rt.click("fx-next-track");
        for key in [
            "fx-add-filter",
            "fx-add-delay",
            "fx-add-reverb",
            "fx-add-chorus",
        ] {
            rt.click(key);
        }
        rt.settle_all();
        // Land the final insert's reveal before measuring the drag source.
        rt.frame(0.016);
        let original = ids(&rt);
        let target = DeviceTarget::Track(rt.state.song.doc().tracks()[1].id());
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let [left, _, _, _] = rt.presented("fx-board-strip").unwrap().0;
        let (x, y) = rt.find(&format!("board-node-{}", original[3])).unwrap();
        assert!(rt.state.fx.board_scroll.get() > 0.);
        rt.pointer_down(x, y);
        rt.pointer_move(x - 30., y);
        rt.frame(0.016);
        assert_eq!(
            rt.state.fx.dragging,
            Some(original[3]),
            "compact drag did not start at {x},{y}"
        );
        rt.pointer_move(left + 2., y);
        for _ in 0..80 {
            rt.frame(0.016);
        }
        assert!(
            rt.state.fx.board_scroll.get() < 1.,
            "edge x={left} scroll={} insertion={:?}",
            rt.state.fx.board_scroll.get(),
            rt.state.fx.insertion
        );
        assert_eq!(rt.state.fx.insertion, Some(0));
        let drag = DeviceDrag {
            device: original[3],
            source: rail::Binding::new(&rt.state, target),
        };
        rail::release(&mut rt.state, target, &drag, Metrics::standard(), 0., true);
        assert_eq!(ids(&rt), original);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        rt.pointer_up(left + 2., y);
        rt.frame(0.016);
        assert_eq!(
            ids(&rt),
            [original[3], original[0], original[1], original[2]]
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        Ok(())
    }

    #[test]
    fn board_context_menu_bypasses_reflects_state_and_light_dismisses() -> anyhow::Result<()> {
        let mut rt = page_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-saturation");
        let id = ids(&rt)[0];
        let node = format!("board-node-{id}");

        right_click(&mut rt, &node);
        assert!(rt.find("board-menu-popup").is_some(), "pedal menu opens");
        assert_eq!(
            menu_label(&rt, "board-menu-bypass").as_deref(),
            Some("Bypass")
        );
        assert!(
            menu_disabled(&rt, "board-menu-left"),
            "only node cannot move left"
        );
        assert!(
            menu_disabled(&rt, "board-menu-right"),
            "only node cannot move right"
        );
        rt.click("board-menu-bypass");
        rt.frame(1.0 / 60.0);
        assert!(
            rt.find("board-menu-popup").is_none(),
            "action closes the menu"
        );
        assert!(
            !rt.state.song.doc().tracks()[1].devices()[0].enabled(),
            "Bypass toggles the device off"
        );

        right_click(&mut rt, &node);
        assert_eq!(
            menu_label(&rt, "board-menu-bypass").as_deref(),
            Some("Enable")
        );
        // A press elsewhere in the rack is swallowed by the light-dismiss scrim:
        // the menu closes without selecting or editing anything underneath.
        rt.pointer_down(1050.0, 740.0);
        rt.pointer_up(1050.0, 740.0);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.find("board-menu-popup").is_none(),
            "outside press dismisses"
        );
        assert!(
            !rt.state.song.doc().tracks()[1].devices()[0].enabled(),
            "dismissal does not alter the bypassed device"
        );
        assert!(
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(node.as_str()))
                .is_some_and(|e| e.focused),
            "light dismissal returns focus to the invoking pedal"
        );
        Ok(())
    }

    #[test]
    fn board_context_menu_moves_removes_and_keyboard_activates() -> anyhow::Result<()> {
        let mut rt = page_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-saturation");
        rt.click("fx-add-delay");
        rt.click("fx-add-filter");
        let original = ids(&rt);
        let (a, b, c) = (original[0], original[1], original[2]);

        right_click(&mut rt, &format!("board-node-{a}"));
        rt.click("board-menu-right");
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), vec![b, a, c], "Move right reorders once");

        right_click(&mut rt, &format!("board-node-{a}"));
        rt.click("board-menu-left");
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), original, "Move left restores the order");

        // Keyboard navigation skips the disabled Move-left edge item: Down
        // lands on Move right and Enter activates it.
        right_click(&mut rt, &format!("board-node-{a}"));
        key_tap(&mut rt, Key::Down);
        key_tap(&mut rt, Key::Enter);
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), vec![b, a, c], "Enter activates the roving item");

        right_click(&mut rt, &format!("board-node-{a}"));
        rt.click("board-menu-remove");
        rt.frame(1.0 / 60.0);
        assert_eq!(ids(&rt), vec![b, c], "Remove deletes exactly that pedal");
        assert!(rt.find("board-menu-popup").is_none());
        assert_eq!(
            rt.state.fx.device,
            Some(c),
            "selection moves to the pedal sliding into the removed slot"
        );
        let fallback_key = format!("board-node-{c}");
        assert!(
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(fallback_key.as_str()))
                .is_some_and(|e| e.focused),
            "remove returns keyboard focus to that neighboring pedal"
        );
        Ok(())
    }

    #[test]
    fn bypassed_nodes_are_labeled_and_the_empty_chain_renders() -> anyhow::Result<()> {
        let mut rt = compact_runtime()?;
        rt.click("fx-next-track");
        // Track 1 starts empty: the board shows the empty state without nodes.
        assert!(rt.find("fx-board").is_some());
        assert!(rt.find("fx-board-strip").is_some());
        rt.click("fx-add-chorus");
        let id = ids(&rt)[0];
        fn label(rt: &Runtime<Studio>, key: &str) -> Option<String> {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .and_then(|e| e.label.clone())
        }
        let key = format!("board-node-{id}");
        assert!(!label(&rt, &key).unwrap().contains("bypassed"));
        rt.click("fx-bypass");
        rt.frame(1.0 / 60.0);
        assert!(label(&rt, &key).unwrap().contains("bypassed"));

        // Overflowing the narrow compact column scrolls the freshly inserted
        // (and therefore selected) node back into view.
        rt.click("fx-add-filter");
        rt.click("fx-add-delay");
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.fx.board_scroll.get() > 0.0,
            "compact strip scrolls to the selected node, offset {}",
            rt.state.fx.board_scroll.get()
        );
        // Because the appended node is last, the reveal targets the end of the
        // signal path rather than the node's own right edge. That lands at the
        // horizontal scroll maximum, exposing the output cable and jack instead
        // of leaving the pedal flush against the clip.
        let elements = rt.elements();
        let strip_w = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("fx-board-strip"))
            .map(|e| e.rect[2])
            .expect("board strip is measured");
        let content_w = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("fx-board-content"))
            .map(|e| e.rect[2])
            .expect("board content is measured");
        let max = (content_w - strip_w).max(0.0);
        assert!(
            (rt.state.fx.board_scroll.get() - max).abs() < 1.5,
            "end reveal lands at max {max}, got {}",
            rt.state.fx.board_scroll.get()
        );
        Ok(())
    }
}
