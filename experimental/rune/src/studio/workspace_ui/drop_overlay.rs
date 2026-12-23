//! File-drop overlay (UIW21, integrated by U09): visible only while the host
//! says a typed in-app payload drag is genuinely active — never a decorative
//! "drop files here" billboard and never an advertisement for operating-system
//! drag and drop. Targets are host-supplied with honest accepts flags; hover
//! feedback is visual only, release over an accepting target emits the typed
//! delivery intent, release anywhere else emits nothing, and non-accepting
//! targets are visibly incapable and never dispatch. Self-contained behind
//! `DropOverlayHost`.
//!
//! Scope note (U09): Rune's `.on_drop_files` reports OS file drops only at
//! release (paths, no hover point or drag-active state). Studio therefore
//! mounts this overlay only for real in-app browser payloads
//! (`BrowserFileDrag`, `BrowserForgeDrag`) and never labels it as an OS
//! file-drop target.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::S1;
use rune::{Color, Cx, El, Key, Phase, col, row, text};

pub const ROW_HEIGHT: f32 = 44.0;
pub const OVERLAY_WIDTH: f32 = 480.0;
/// Positioning estimate for the padded passive `target_card` (row width plus
/// padding and border); hosts clamp it inside their own surface.
pub const CARD_WIDTH: f32 = OVERLAY_WIDTH + 24.0;

#[derive(Clone, Debug, PartialEq)]
pub struct DropTarget {
    pub key: String,
    pub label: String,
    /// Honest capability: a target that cannot accept the current payload
    /// is visibly incapable and never dispatches.
    pub accepts: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DropOverlayModel {
    pub key: String,
    /// Host truth: a drop is genuinely in progress. When false the
    /// overlay renders nothing at all.
    pub active: bool,
    /// What is being dragged, host-supplied exact label (e.g. the file
    /// name). `None` when the host cannot know — the row simply omits it
    /// rather than inventing one.
    pub payload_label: Option<String>,
    pub targets: Vec<DropTarget>,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DropOverlayUi {
    /// Pointer position while active — hover is visual only.
    pub pointer: Option<(f32, f32)>,
    pub gesture_seq: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DropOverlayAction {
    /// Pointer moved within the overlay (overlay-local coordinates).
    Hover { overlay: String, x: f32, y: f32 },
    /// Pointer released — resolution happens here.
    Release {
        overlay: String,
        x: f32,
        y: f32,
        revision: u64,
    },
    /// Escape pressed — typed cancel request; the host owns ending the
    /// actual OS drag.
    CancelRequest { overlay: String, revision: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum DropOverlayIntent {
    DropDelivered {
        overlay: String,
        target: String,
        gesture_id: u64,
    },
    CancelRequested {
        overlay: String,
        gesture_id: u64,
    },
}

pub trait DropOverlayHost {
    fn drop_overlay_ui(&self) -> &DropOverlayUi;
    fn drop_overlay_ui_mut(&mut self) -> &mut DropOverlayUi;
    fn drop_overlay_model(&self, key: &str) -> Option<&DropOverlayModel>;
    fn emit_drop_overlay(&mut self, intent: DropOverlayIntent);
}

/// Which target row (if any) a y position falls in. Geometry is the
/// view's exact row layout — computed once, shared by render and hit
/// resolution so they cannot disagree.
pub fn target_at(model: &DropOverlayModel, x: f32, y: f32) -> Option<usize> {
    if x < 0.0 || x > OVERLAY_WIDTH || y < 0.0 {
        return None;
    }
    let index = (y / ROW_HEIGHT).floor() as usize;
    (index < model.targets.len()).then_some(index)
}

pub fn reduce<S: DropOverlayHost>(s: &mut S, action: DropOverlayAction) -> Vec<DropOverlayIntent> {
    match action {
        DropOverlayAction::Hover { overlay, x, y } => {
            if !s
                .drop_overlay_model(&overlay)
                .is_some_and(|model| model.active)
            {
                return vec![];
            }
            let ui = s.drop_overlay_ui_mut();
            ui.pointer = Some((x, y));
            vec![]
        }
        DropOverlayAction::Release {
            overlay,
            x,
            y,
            revision,
        } => {
            let Some(model) = s.drop_overlay_model(&overlay) else {
                return vec![];
            };
            if model.revision != revision || !model.active {
                return vec![];
            }
            let target = target_at(model, x, y);
            let accepts = target.map(|i| model.targets[i].accepts).unwrap_or(false);
            let target_key = target.map(|i| model.targets[i].key.clone());
            {
                let ui = s.drop_overlay_ui_mut();
                ui.pointer = None;
                if !accepts {
                    return vec![];
                }
                ui.gesture_seq += 1;
            }
            let id = s.drop_overlay_ui().gesture_seq;
            vec![DropOverlayIntent::DropDelivered {
                overlay,
                target: target_key.expect("accepting target has a key"),
                gesture_id: id,
            }]
        }
        DropOverlayAction::CancelRequest { overlay, revision } => {
            let Some(model) = s.drop_overlay_model(&overlay) else {
                return vec![];
            };
            if model.revision != revision || !model.active {
                return vec![];
            }
            let ui = s.drop_overlay_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            ui.pointer = None;
            vec![DropOverlayIntent::CancelRequested {
                overlay,
                gesture_id: id,
            }]
        }
    }
}

pub fn dispatch_drop_overlay<S: DropOverlayHost>(s: &mut S, action: DropOverlayAction) {
    for intent in reduce(s, action) {
        s.emit_drop_overlay(intent);
    }
}

fn hot_target(model: &DropOverlayModel, ui: &DropOverlayUi) -> Option<usize> {
    let (x, y) = ui.pointer?;
    target_at(model, x, y)
}

fn target_label(target: &DropTarget, hovered: bool) -> String {
    if target.accepts {
        if hovered {
            format!("{} — release to drop", target.label)
        } else {
            target.label.clone()
        }
    } else if hovered {
        format!("{} — cannot accept here", target.label)
    } else {
        format!("{} — cannot accept", target.label)
    }
}

fn target_color(target: &DropTarget, hovered: bool, t: Tokens) -> Color {
    if target.accepts {
        if hovered { t.accent } else { t.text }
    } else if hovered {
        t.warning
    } else {
        t.secondary
    }
}

/// Geometry contract: rows start at y = 0 and advance by `ROW_HEIGHT`, so
/// `target_at` and the rendered rows can never disagree. Shared by the
/// interactive `view` and the passive `target_card`.
fn target_rows(
    key: &str,
    t: Tokens,
    model: &DropOverlayModel,
    hot: Option<usize>,
    width: f32,
) -> El {
    let width = width.max(1.0);
    let mut rows = col()
        .key(key.to_string())
        .role("group")
        .label("Drop targets");
    for (i, target) in model.targets.iter().enumerate() {
        let hovered = hot == Some(i);
        let fill = if hovered {
            if target.accepts {
                t.raised
            } else {
                t.warning.alpha(0.16)
            }
        } else {
            t.panel
        };
        rows = rows.child(
            row()
                .key(format!("{key}-target-{}", target.key))
                .h(ROW_HEIGHT)
                .w(width)
                .radius(4.0)
                .fill(fill)
                .px(S1)
                .child(
                    text(target_label(target, hovered))
                        .font(CAPTION)
                        .color(target_color(target, hovered, t))
                        .w((width - 3.0 * S1).max(1.0))
                        .truncate()
                        .key(format!("{key}-target-label-{i}")),
                ),
        );
    }
    rows
}

pub fn view<S: DropOverlayHost + 'static>(
    s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &DropOverlayModel,
) -> El {
    let key = format!("wui-drop-{}", model.key);
    if !model.active {
        // Inactive: the overlay does not exist — no billboard, no hint.
        return col().key(format!("{key}-inactive")).w(0.0).h(0.0);
    }
    let revision = model.revision;
    let okey = model.key.clone();
    let okey2 = model.key.clone();
    let okey3 = model.key.clone();
    let hot = hot_target(model, s.drop_overlay_ui());

    // Geometry contract: the interactive column starts exactly at target
    // row 0 — the payload label lives OUTSIDE it so local y/ROW_HEIGHT
    // resolution always matches what is on screen.
    let interactive = target_rows(&key, t, model, hot, OVERLAY_WIDTH)
        .focusable(true)
        .label("drop overlay")
        .role("group")
        .on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| match d.phase {
            Phase::Down | Phase::Move => {
                dispatch_drop_overlay(
                    s,
                    DropOverlayAction::Hover {
                        overlay: okey.clone(),
                        x: d.x,
                        y: d.y,
                    },
                );
            }
            Phase::Up => {
                let live = match s.drop_overlay_model(&okey2) {
                    Some(m) => m.revision,
                    None => return,
                };
                if d.cancelled() || d.escaped() {
                    dispatch_drop_overlay(
                        s,
                        DropOverlayAction::CancelRequest {
                            overlay: okey2.clone(),
                            revision: live,
                        },
                    );
                } else {
                    dispatch_drop_overlay(
                        s,
                        DropOverlayAction::Release {
                            overlay: okey2.clone(),
                            x: d.x,
                            y: d.y,
                            revision: live,
                        },
                    );
                }
            }
        })
        .on_key_preview(move |s: &mut S, ev, _tx| {
            if ev.key != Key::Escape {
                return false;
            }
            dispatch_drop_overlay(
                s,
                DropOverlayAction::CancelRequest {
                    overlay: okey3.clone(),
                    revision,
                },
            );
            true
        });
    let mut outer = col().key(format!("{key}-outer")).gap(S1);
    if let Some(payload) = &model.payload_label {
        outer = outer.child(
            text(payload.clone())
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-payload")),
        );
    }
    outer.child(interactive)
}

/// Purely presentational target card for hosts that own payload hover and
/// drop routing on the underlying surface (U09 arrangement lanes). It reuses
/// the same keys, row geometry and honest `accepts` treatment as `view`, but
/// never captures pointer or keyboard input and never dispatches intents.
/// Mount it only while a real in-app payload drag is active; never use it to
/// advertise operating-system drag and drop.
pub fn target_card(ui: &DropOverlayUi, t: Tokens, model: &DropOverlayModel) -> El {
    target_card_sized(ui, t, model, CARD_WIDTH)
}

/// Width-bounded passive card so compact/docked arrangements keep the whole
/// payload and every target row inside their visible surface.
pub fn target_card_sized(
    ui: &DropOverlayUi,
    t: Tokens,
    model: &DropOverlayModel,
    max_width: f32,
) -> El {
    let key = format!("wui-drop-{}", model.key);
    if !model.active {
        return col().key(format!("{key}-inactive")).w(0.0).h(0.0);
    }
    let max_width = max_width.max(128.0);
    let row_width = (max_width - 2.0 * S1).clamp(112.0, OVERLAY_WIDTH);
    let hot = hot_target(model, ui);
    let mut outer = col()
        .key(format!("{key}-outer"))
        .role("group")
        .label("Drop target")
        .max_w(max_width)
        .gap(S1)
        .padding(S1)
        .radius(6.0)
        .border(1.0, t.stroke)
        .fill(t.panel);
    if let Some(payload) = &model.payload_label {
        outer = outer.child(
            text(payload.clone())
                .font(CAPTION)
                .color(t.text)
                .w(row_width)
                .truncate()
                .key(format!("{key}-payload")),
        );
    }
    outer.child(target_rows(&key, t, model, hot, row_width))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host {
        ui: DropOverlayUi,
        model: Option<DropOverlayModel>,
        emitted: Vec<DropOverlayIntent>,
    }

    impl DropOverlayHost for Host {
        fn drop_overlay_ui(&self) -> &DropOverlayUi {
            &self.ui
        }
        fn drop_overlay_ui_mut(&mut self) -> &mut DropOverlayUi {
            &mut self.ui
        }
        fn drop_overlay_model(&self, key: &str) -> Option<&DropOverlayModel> {
            self.model.as_ref().filter(|model| model.key == key)
        }
        fn emit_drop_overlay(&mut self, intent: DropOverlayIntent) {
            self.emitted.push(intent);
        }
    }

    fn host(active: bool, revision: u64) -> Host {
        Host {
            ui: DropOverlayUi::default(),
            model: Some(DropOverlayModel {
                key: "arrange".into(),
                active,
                payload_label: Some("Audio file · break.wav".into()),
                targets: vec![
                    DropTarget {
                        key: "lane-1".into(),
                        label: "Track 02 · Soft sub — bar 1.00".into(),
                        accepts: true,
                    },
                    DropTarget {
                        key: "no-lane".into(),
                        label: "No track lane — drop a Forge preset on an existing track".into(),
                        accepts: false,
                    },
                ],
                revision,
            }),
            emitted: Vec::new(),
        }
    }

    #[test]
    fn target_geometry_matches_row_height_and_card_bounds() {
        let h = host(true, 1);
        let model = h.model.as_ref().unwrap();
        assert_eq!(target_at(model, 0.0, 0.0), Some(0));
        assert_eq!(target_at(model, OVERLAY_WIDTH, ROW_HEIGHT - 0.01), Some(0));
        assert_eq!(target_at(model, 0.0, ROW_HEIGHT), Some(1));
        assert_eq!(target_at(model, 0.0, ROW_HEIGHT * 2.0), None);
        assert_eq!(target_at(model, -1.0, 0.0), None);
        assert_eq!(target_at(model, OVERLAY_WIDTH + 1.0, 0.0), None);
    }

    #[test]
    fn release_accepts_only_live_accepting_targets_and_clears_hover() {
        let mut h = host(true, 7);
        let intents = reduce(
            &mut h,
            DropOverlayAction::Hover {
                overlay: "arrange".into(),
                x: 10.0,
                y: 10.0,
            },
        );
        assert!(intents.is_empty());
        assert_eq!(h.ui.pointer, Some((10.0, 10.0)));
        // Rejecting target: clears pointer, emits nothing, never bumps gesture.
        let intents = reduce(
            &mut h,
            DropOverlayAction::Release {
                overlay: "arrange".into(),
                x: 10.0,
                y: ROW_HEIGHT + 1.0,
                revision: 7,
            },
        );
        assert!(intents.is_empty());
        assert_eq!(h.ui.pointer, None);
        assert_eq!(h.ui.gesture_seq, 0);
        // Stale revision refuses even over an accepting row.
        dispatch_drop_overlay(
            &mut h,
            DropOverlayAction::Release {
                overlay: "arrange".into(),
                x: 10.0,
                y: 10.0,
                revision: 6,
            },
        );
        assert!(h.emitted.is_empty());
        // Live accepting row delivers exactly one gesture.
        dispatch_drop_overlay(
            &mut h,
            DropOverlayAction::Release {
                overlay: "arrange".into(),
                x: 10.0,
                y: 10.0,
                revision: 7,
            },
        );
        assert_eq!(
            h.emitted,
            vec![DropOverlayIntent::DropDelivered {
                overlay: "arrange".into(),
                target: "lane-1".into(),
                gesture_id: 1,
            }]
        );
        assert_eq!(h.ui.gesture_seq, 1);
        assert_eq!(h.ui.pointer, None);
    }

    #[test]
    fn inactive_overlay_ignores_hover_release_and_cancel() {
        let mut h = host(false, 3);
        dispatch_drop_overlay(
            &mut h,
            DropOverlayAction::Hover {
                overlay: "arrange".into(),
                x: 0.0,
                y: 0.0,
            },
        );
        dispatch_drop_overlay(
            &mut h,
            DropOverlayAction::Release {
                overlay: "arrange".into(),
                x: 0.0,
                y: 0.0,
                revision: 3,
            },
        );
        dispatch_drop_overlay(
            &mut h,
            DropOverlayAction::CancelRequest {
                overlay: "arrange".into(),
                revision: 3,
            },
        );
        assert!(h.emitted.is_empty());
        assert_eq!(h.ui.pointer, None);
        assert_eq!(h.ui.gesture_seq, 0);
    }

    #[test]
    fn cancel_requests_one_stale_checked_gesture() {
        let mut h = host(true, 4);
        h.ui.pointer = Some((0.0, 0.0));
        dispatch_drop_overlay(
            &mut h,
            DropOverlayAction::CancelRequest {
                overlay: "arrange".into(),
                revision: 3,
            },
        );
        assert!(h.emitted.is_empty());
        dispatch_drop_overlay(
            &mut h,
            DropOverlayAction::CancelRequest {
                overlay: "arrange".into(),
                revision: 4,
            },
        );
        assert_eq!(
            h.emitted,
            vec![DropOverlayIntent::CancelRequested {
                overlay: "arrange".into(),
                gesture_id: 1,
            }]
        );
        assert_eq!(h.ui.pointer, None);
    }
}
