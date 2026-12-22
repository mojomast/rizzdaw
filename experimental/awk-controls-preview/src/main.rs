//! Standalone preview application for the AWK01 plugin parameter knob panel.
//!
//! Mounts the shared `design` tokens and `studio::awk_controls` modules by
//! path (matching Studio's own module layout) with a deterministic mock host,
//! a stand-in arrangement pane on top, a draggable divider, and the dockable
//! inspector panel below.
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../rune/src/design.rs"]
pub mod design;

#[allow(dead_code)]
#[path = "../../rune/src/studio/awk_controls/mod.rs"]
pub mod awk_controls;

pub mod mock_host;

use awk_controls::inspector::InspectorHost;
use awk_controls::{EffectSnapshot, EffectStatus, InspectorState};
use design::{CAPTION, Direction, HAIRLINE, LABEL, SECTION, Tokens};
use mock_host::{EffectId, MockHost};
use rune::tok::space::{S1, S2};
use rune::{Cursor, Cx, Drag, El, Phase, Tx, col, el, row, text};

/// Minimum height the stand-in arrangement area always preserves.
pub const MIN_ARRANGE_H: f32 = 140.0;
/// Draggable divider height between the arrangement area and bottom inspector.
pub const DIVIDER_H: f32 = 8.0;
/// Minimum panel height when the window is tall enough.
pub const MIN_PANEL_H: f32 = 160.0;

pub struct Preview {
    pub host: MockHost,
    pub inspector: InspectorState,
    pub panel_height: f32,
    pub direction: Direction,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            host: MockHost::new(),
            inspector: InspectorState::new(),
            panel_height: 400.0,
            direction: Direction::Precision,
        }
    }
}

impl Preview {
    pub fn select_effect(&mut self, id: EffectId) {
        self.host.select(id);
        self.reconcile_and_drain();
    }

    pub fn remove_current_effect(&mut self) {
        self.host.remove_current();
        self.reconcile_and_drain();
    }

    pub fn trigger_outside_change(&mut self) {
        self.host.trigger_outside_change_button();
        self.reconcile_and_drain();
    }

    #[cfg(test)]
    pub fn apply_outside_change(&mut self, param_id: u32, normalized: f64) {
        self.host.apply_outside_change(param_id, normalized);
        self.reconcile_and_drain();
    }

    pub fn toggle_bypass(&mut self) {
        let next = match self.host.snapshot().map(|s| &s.status) {
            Some(EffectStatus::Live) => Some(EffectStatus::Bypassed),
            Some(EffectStatus::Bypassed) => Some(EffectStatus::Live),
            _ => None,
        };
        if let Some(status) = next {
            self.host.set_current_status(status);
            self.reconcile_and_drain();
        }
    }

    pub fn reconcile_and_drain(&mut self) {
        self.inspector.reconcile(self.host.snapshot());
        let intents = self.inspector.drain_intents();
        if !intents.is_empty() {
            self.host.apply_intents(intents);
        }
    }
}

impl InspectorHost for Preview {
    fn inspector(&self) -> &InspectorState {
        &self.inspector
    }

    fn inspector_mut(&mut self) -> &mut InspectorState {
        &mut self.inspector
    }

    fn effect_snapshot(&self) -> Option<&EffectSnapshot> {
        self.host.snapshot()
    }

    fn inspector_parts_mut(&mut self) -> (&mut InspectorState, Option<&EffectSnapshot>) {
        (&mut self.inspector, self.host.snapshot())
    }

    fn on_inspector_intents(&mut self) {
        let intents = self.inspector.drain_intents();
        if !intents.is_empty() {
            self.host.apply_intents(intents);
        }
    }
}

fn host_button(
    t: Tokens,
    key: &'static str,
    label: &'static str,
    active: bool,
    on_press: impl Fn(&mut Preview, &mut Tx) + 'static,
) -> El {
    let face = row()
        .key(key)
        .role("button")
        .label(label)
        .center()
        .h(24.0)
        .px(S2)
        .radius(t.control_radius)
        .border(HAIRLINE, if active { t.accent } else { t.stroke })
        .fill(if active { t.raised } else { t.panel })
        .child(
            text(label)
                .font(CAPTION)
                .color(if active { t.accent } else { t.text }),
        );
    t.interactive(face)
        .press_on_return()
        .instant_changes()
        .on_press(on_press)
}

fn arrangement_pane(s: &Preview, t: Tokens, width: f32, height: f32) -> El {
    let selected = s.host.selected();
    let mut buttons = row().w_full().min_w(0.0).flex_wrap().gap(S1);
    for id in EffectId::ALL {
        let present = s.host.has_effect(id);
        let active = selected == Some(id);
        if present {
            buttons = buttons.child(host_button(
                t,
                id.button_key(),
                id.label(),
                active,
                move |s, tx| {
                    s.select_effect(id);
                    tx.scroll_to_instant("awk-param-scroll", 0.0, 0.0);
                    tx.instant();
                },
            ));
        }
    }
    buttons = buttons
        .child(host_button(
            t,
            "mock-remove-effect",
            "Remove effect",
            false,
            |s, tx| {
                s.remove_current_effect();
                tx.instant();
            },
        ))
        .child(host_button(
            t,
            "mock-outside-change",
            "Outside change",
            false,
            |s, tx| {
                s.trigger_outside_change();
                tx.instant();
            },
        ))
        .child(host_button(
            t,
            "mock-toggle-bypass",
            "Toggle bypass",
            s.host
                .snapshot()
                .is_some_and(|sn| sn.status == EffectStatus::Bypassed),
            |s, tx| {
                s.toggle_bypass();
                tx.instant();
            },
        ));

    let banner = row()
        .w_full()
        .min_w(0.0)
        .center_y()
        .gap(S2)
        .child(
            row()
                .key("mock-host-badge")
                .px(S2)
                .h(22.0)
                .center()
                .radius(t.control_radius)
                .border(HAIRLINE, t.warning)
                .fill(t.raised)
                .child(text("MOCK HOST").font(CAPTION).color(t.warning)),
        )
        .child(
            text("Arrangement")
                .font(SECTION)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(format!("Intents: {}", s.host.recorded_intents().len()))
                .font(CAPTION)
                .color(t.secondary)
                .key("mock-intent-count"),
        );

    let mut lanes = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(S1)
        .clip_rounded(0.0);
    for (idx, name) in ["Bass", "Synth Lead", "Drums"].iter().enumerate() {
        lanes = lanes.child(
            row()
                .w_full()
                .h(24.0)
                .px(S2)
                .center_y()
                .gap(S2)
                .radius(t.control_radius)
                .border(HAIRLINE, t.stroke)
                .fill(t.panel)
                .child(
                    el().size(6.0, 14.0)
                        .radius(2.0)
                        .fill(t.tracks[idx % t.tracks.len()])
                        .a11y_hidden(),
                )
                .child(text(*name).font(LABEL).color(t.secondary).truncate()),
        );
    }

    col()
        .key("awk-arrangement")
        .size(width, height)
        .min_w(0.0)
        .min_h(0.0)
        .px(S2)
        .py(S2)
        .gap(S2)
        .fill(t.background)
        .clip_rounded(0.0)
        .child(banner)
        .child(buttons)
        .child(lanes)
}

pub fn view(s: &Preview, cx: &mut Cx<Preview>) -> El {
    let t = s.direction.tokens();
    cx.help_look(t.help_look());
    let (win_w, win_h) = cx.window_size();

    let max_panel_h = (win_h - MIN_ARRANGE_H - DIVIDER_H).max(0.0);
    let min_panel_h = MIN_PANEL_H.min(max_panel_h);
    let panel_h = s.panel_height.clamp(min_panel_h, max_panel_h);
    let arrange_h = (win_h - panel_h - DIVIDER_H).max(0.0);

    let arrange = arrangement_pane(s, t, win_w, arrange_h);

    let divider = row()
        .key("awk-divider")
        .role("separator")
        .label("Resize plugin panel")
        .size(win_w, DIVIDER_H)
        .center()
        .fill(t.panel)
        .border(HAIRLINE, t.stroke)
        .hit()
        .cursor(Cursor::ResizeNs)
        .on_drag(move |s: &mut Preview, d: &mut Drag, tx: &mut Tx| {
            tx.instant();
            match d.phase {
                Phase::Down => {
                    d.data = s.panel_height.clamp(min_panel_h, max_panel_h);
                }
                Phase::Move => {
                    s.panel_height = (d.data - d.dy).clamp(min_panel_h, max_panel_h);
                }
                Phase::Up => {
                    if d.cancelled() {
                        s.panel_height = d.data;
                    }
                }
            }
        })
        .child(
            el().size(36.0, 2.0)
                .radius(1.0)
                .fill(t.secondary)
                .a11y_hidden(),
        );

    let panel = awk_controls::inspector::view::<Preview>(s, cx, t, (win_w, panel_h));
    let overlay = awk_controls::inspector::overlay::<Preview>(s, cx, t);

    col()
        .key("awk-root")
        .size(win_w, win_h)
        .fill(t.background)
        .child(arrange)
        .child(divider)
        .child(panel)
        .child(overlay)
}

fn main() {
    rune::run(rune::AppSpec::new(
        "RizzDAW Studio — Plugin Knob Panel (MOCK HOST)",
        (1280.0, 820.0),
        Preview::default,
        view,
    ));
}

#[cfg(test)]
mod tests;
