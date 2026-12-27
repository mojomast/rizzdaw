//! Project only solved, active panes. A move chooses a destination without
//! removing the source first; Escape needs no reverse edit or history entry.
use super::{Palette, Studio, active, can_leave, compose::Compose, placement};
use rizz_workspace_model::{
    Axis, DropEdge, DropTarget, DropZoneKind, SplitGroupGeometry, WindowId,
};
use rune::{Cx, El, Phase, ScrollSpec, Tx, col, el, row};

#[derive(Clone, Copy)]
pub(super) struct Move {
    source: super::Panel,
    revision: u64,
    geometry: [f32; 4],
    preview: Option<(DropTarget, rizz_workspace_model::Rect)>,
}

// Only the grip captures. The layout is unchanged until release so the
// pointer remains in one client coordinate system throughout the gesture.
pub(super) fn grip(s: &Studio, p: &Palette, w: f32, h: f32, header: f32) -> El {
    let x = w - 296. * p.scale;
    let y = (header - 28. * p.scale) * 0.5;
    let geometry = [w, h, x, y - header];
    let source = s.workspace.lower.left();
    let session = s.session_id;
    let revision = s.workspace.lower.current().revision();
    el().key("compose-grip")
        .size(26. * p.scale, 28. * p.scale)
        .absolute(x, y)
        .label("Drag selected tab to a pane")
        .help("Drag to split or stack. For keyboard placement, choose Move tab.")
        .fill(p.grid)
        .hover_fill(p.accent.alpha(0.35))
        .radius(4.)
        .center()
        .child(
            col()
                .gap(3.)
                .child(el().size(12., 2.).fill(p.ink))
                .child(el().size(12., 2.).fill(p.ink))
                .child(el().size(12., 2.).fill(p.ink)),
        )
        .disabled(s.automation.active())
        .on_drag(move |s: &mut Studio, d, tx| {
            if s.session_id != session {
                return;
            }
            if d.phase == Phase::Down && active(s) && s.workspace.docking.is_none() && can_leave(s)
            {
                s.workspace.dragging = Some(Move {
                    source,
                    revision,
                    geometry,
                    preview: None,
                });
            }
            let Some(mut drag) = s.workspace.dragging.take() else {
                return;
            };
            if d.cancelled() {
                // Rune consumes Escape to cancel an active drag before key
                // handlers, so restore focus here rather than in workspace::escape.
                if d.escaped() && active(s) {
                    placement::focus_live_trigger(tx);
                }
                tx.instant();
                return;
            }
            if !active(s)
                || s.automation.active()
                || drag.geometry != geometry
                || drag.source != s.workspace.lower.left()
                || drag.revision != s.workspace.lower.current().revision()
            {
                return;
            }
            drag.preview = s
                .workspace
                .lower
                .preview_drop([w, h], [x + d.x, y - header + d.y]);
            if d.phase == Phase::Up {
                if let Some((target, _)) = drag.preview
                    && s.workspace.lower.dock(target)
                {
                    placement::finish(s, drag.source, tx);
                }
            } else {
                s.workspace.dragging = Some(drag);
            }
            tx.instant();
        })
}

fn snap(p: &Palette, target: DropTarget, r: rizz_workspace_model::Rect) -> El {
    use crate::workspace_ui::panel_drop::DropZone;
    let zone = match target.kind {
        DropZoneKind::Center => DropZone::Center,
        DropZoneKind::Edge(DropEdge::Left) => DropZone::Left,
        DropZoneKind::Edge(DropEdge::Right) => DropZone::Right,
        DropZoneKind::Edge(DropEdge::Top) => DropZone::Top,
        DropZoneKind::Edge(DropEdge::Bottom) => DropZone::Bottom,
    };
    el().key("compose-snap")
        .absolute(r.x() as f32, r.y() as f32)
        .size(r.width() as f32, r.height() as f32)
        .fill(p.accent.alpha(0.19))
        .border(2., p.accent)
        .center()
        .child(
            el().size(144. * p.scale, 30. * p.scale)
                .fill(p.panel)
                .radius(5.)
                .center()
                .child(p.label(zone.label(), 13., 650., p.accent)),
        )
}

pub(super) fn toolbar_width(w: f32, u: f32, solo: bool) -> f32 {
    if solo {
        128. * u
    } else if w >= 760. + 608. * u {
        608. * u
    } else if w >= 760. + 504. * u {
        504. * u
    } else if w >= 320. + 384. * u {
        384. * u
    } else {
        264. * u
    }
}

fn divider(
    p: &Palette,
    split: SplitGroupGeometry,
    root: bool,
    revision: u64,
    session: rizz_core::ProjectId,
) -> El {
    let group = split.group;
    let vertical = split.axis == Axis::Vertical;
    let rect = split.hit_rect.expect("visible splitter");
    let (x, y, w, h) = (
        rect.x() as f32,
        rect.y() as f32,
        rect.width() as f32,
        rect.height() as f32,
    );
    let origin = if vertical {
        split.extent.y()
    } else {
        split.extent.x()
    };
    let percent = |v: f64| (v - origin) / split.extent_length() * 100.;
    let value = percent(split.actual_center);
    let key = if root {
        "compose-divider".into()
    } else {
        format!("compose-divider-{}", group.0)
    };
    let name = if vertical { "Top height" } else { "Left width" };
    let handle = if vertical {
        (52. * p.scale, 3.)
    } else {
        (3., 52. * p.scale)
    };
    let grip = el()
        .size(handle.0, handle.1)
        .radius(1.5)
        .fill(p.dim)
        .a11y_hidden();
    let base = el().key(key).size(w, h).absolute(x, y).center().child(grip);
    if split.pinned() {
        return base.a11y_hidden();
    }
    let current = move |s: &Studio| {
        active(s)
            && s.session_id == session
            && s.workspace.docking.is_none()
            && s.workspace.solo.is_none()
            && s.workspace.lower.current().revision() == revision
    };
    base.role("slider")
        .label(format!("{name} {value:.0} percent"))
        .range_value(value, percent(split.legal_start), percent(split.legal_end))
        .range_step(2.)
        .cursor(if vertical {
            rune::Cursor::ResizeNs
        } else {
            rune::Cursor::ResizeEw
        })
        .focusable(true)
        .focus_ring(2., -2., p.accent)
        .hover_fill(p.accent.alpha(0.22))
        .on_step(move |s: &mut Studio, delta, _| {
            if current(s) {
                s.workspace.lower.step_split(split, delta as i32);
            }
        })
        .on_double_press(move |s: &mut Studio, _: &mut Tx| {
            if current(s) {
                s.workspace.lower.resize_group(group, 0.5, true)
            }
        })
        .on_drag(move |s: &mut Studio, d, tx| {
            if !current(s) {
                return;
            }
            if d.cancelled() {
                s.workspace.lower.cancel();
            } else if d.phase == Phase::Down {
                s.workspace.lower.begin_split(split);
            } else {
                let shift = if vertical { d.dy } else { d.dx };
                s.workspace
                    .lower
                    .drag_split(split, shift, d.phase == Phase::Up);
            }
            tx.instant();
        })
}

pub(super) fn view(s: &Studio, cx: &mut Cx<Studio>, p: &Palette, w: f32, h: f32) -> El {
    let host = &s.workspace.lower;
    let Some((solution, width, height)) = host.solution(w, h) else {
        return el();
    };
    let mut tree = el().size(width, height).min_w(width).min_h(height);
    for pane in solution.panels.iter().filter(|pane| pane.active) {
        let Some(panel) = Compose::panel(pane.panel) else {
            continue;
        };
        let r = pane.rect;
        let (x, y, pw, ph) = (
            r.x() as f32,
            r.y() as f32,
            r.width() as f32,
            r.height() as f32,
        );
        let key = format!("compose-pane-{}", panel.key());
        let mut pane = el()
            .key(key.clone())
            .size(pw, ph)
            .absolute(x, y)
            .child(panel.render(s, cx, p, pw, ph));
        if s.workspace.reveal_pane == Some(panel) {
            // A new split may extend past either edge. Wait for its measured
            // bounds, and scroll only the lower region, never Arrangement.
            let revision = host.current().revision();
            let session = s.session_id;
            pane = pane.on_layout_tx(move |s: &mut Studio, _, tx| {
                if s.session_id == session
                    && s.workspace.reveal_pane == Some(panel)
                    && s.workspace.lower.current().revision() == revision
                {
                    s.workspace.reveal_pane = None;
                    tx.scroll_into_view_in("bottom-slot", key.clone());
                    tx.instant();
                }
            });
        }
        tree = tree.child(pane);
    }
    if s.workspace.docking.is_none() {
        let root = host.current().main().group_id();
        for &split in &solution.split_groups {
            if split.window == WindowId::MAIN && split.hit_rect.is_some() {
                let grip = divider(
                    p,
                    split,
                    split.group == root,
                    host.current().revision(),
                    s.session_id,
                );
                tree = tree.child(if width > w && split.pinned() && split.axis == Axis::Horizontal {
                    grip.help("Scroll sideways here to move the split, or over a pane to move its controls")
                } else {
                    grip
                });
            }
        }
    }
    if let Some(drag) = s.workspace.dragging
        && drag.geometry[..2] == [w, h]
        && let Some((target, r)) = drag.preview
    {
        tree = tree.child(snap(p, target, r));
    }
    if width > w {
        tree = row().size(w, height).min_h(height).scroll_x().child(tree);
    }
    if height > h {
        tree = col().size(w, h).scroll(ScrollSpec::default()).child(tree);
    }
    tree
}
