//! Explicit placement stays outside the scrollable pane tree. A musician can
//! split a focused, inactive tab without first replacing the current editor.
use super::{Palette, Panel, Studio, active, can_leave, compose::Compose, show};
use rizz_workspace_model::{DropEdge, DropTarget, DropZoneKind, WindowId};
use rune::{El, Key, ScrollSpec, Tx, col, el, row};

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;

const DIALOG: &str = "compose-placement";
const ZONES: [(&str, DropZoneKind); 5] = [
    ("Left", DropZoneKind::Edge(DropEdge::Left)),
    ("Above", DropZoneKind::Edge(DropEdge::Top)),
    ("Tab", DropZoneKind::Center),
    ("Below", DropZoneKind::Edge(DropEdge::Bottom)),
    ("Right", DropZoneKind::Edge(DropEdge::Right)),
];

#[derive(Clone, Copy)]
pub(super) enum Origin {
    Menu,
    Toolbar,
    Tab(Panel),
}

#[derive(Clone, Copy)]
pub(super) struct Chooser {
    origin: Origin,
    source: Panel,
    session: rizz_core::ProjectId,
    generation: u64,
    revision: u64,
    cursor: Option<DropTarget>,
}

pub(super) fn open(s: &mut Studio, origin: Origin) {
    let source = match origin {
        Origin::Tab(panel) => panel,
        _ => s.workspace.lower.left(),
    };
    if !active(s)
        || s.workspace.docking.is_some()
        || s.workspace.dragging.is_some()
        || s.workspace.lower.previewing()
        || !s
            .workspace
            .chrome
            .tabs
            .iter()
            .any(|tab| tab.key == source.key() && tab.disabled.is_none())
        || !can_leave(s)
    {
        return;
    }
    let state = &mut s.workspace;
    state.move_generation = state.move_generation.wrapping_add(1);
    state.docking = Some(Chooser {
        origin,
        source,
        session: s.session_id,
        generation: state.move_generation,
        revision: state.lower.current().revision(),
        cursor: None,
    });
}

pub(super) fn finish(s: &mut Studio, panel: Panel, tx: &mut Tx) {
    show(s, panel, false);
    // A layout operation returns to the tab, even for Sounds, whose normal
    // activation would move focus into search on the next poll.
    s.workspace.focus_search = false;
    tx.focus_when_shown(format!("wui-tab-{}", panel.key()), true);
    tx.instant();
}

/// Return focus to the Move tab trigger. Resizing can remove the toolbar
/// button while a chooser or grip gesture is active, so fall back to the
/// always-present Compose menu entry point.
pub(super) fn focus_live_trigger(tx: &mut Tx) {
    tx.read_layout("compose-move", |_: &mut Studio, rect, tx| {
        let trigger = if rect.is_some() {
            "compose-move"
        } else {
            "wui-menu-compose"
        };
        tx.focus_when_shown(trigger, true);
    });
}

#[derive(Clone, Copy)]
struct Choice {
    target: DropTarget,
    column: usize,
}

impl Choice {
    fn key(self) -> String {
        format!(
            "compose-drop-{}-{}",
            self.target.group.0, ZONES[self.column].0
        )
    }
}

// Traverse legal cells only. Vertical travel keeps the split edge, falling
// back to the nearest legal column when a stack cannot accept a Tab.
fn navigate(cells: &[Choice], i: usize, key: &Key, shift: bool) -> Option<Choice> {
    let n = cells.len();
    let current = cells[i];
    let back = matches!(key, Key::Left | Key::Up) || (*key == Key::Tab && shift);
    let next = |step: usize| cells[(i + if back { n - step } else { step }) % n];
    match key {
        Key::Home => cells.first().copied(),
        Key::End => cells.last().copied(),
        Key::Tab => Some(next(1)),
        Key::Left | Key::Right => (1..=n)
            .map(next)
            .find(|c| c.target.group == current.target.group),
        Key::Up | Key::Down => {
            let group = (1..n)
                .map(|d| next(d).target.group)
                .find(|&group| group != current.target.group)?;
            cells
                .iter()
                .filter(|c| c.target.group == group)
                .min_by_key(|c| c.column.abs_diff(current.column))
                .copied()
        }
        _ => None,
    }
}

impl Chooser {
    fn owns(self, s: &Studio) -> bool {
        active(s)
            && s.session_id == self.session
            && s.workspace
                .docking
                .is_some_and(|c| c.generation == self.generation)
    }

    pub(super) fn cancel(self, s: &mut Studio, tx: &mut Tx) {
        if !self.owns(s) {
            return;
        }
        s.workspace.docking = None;
        match self.origin {
            Origin::Tab(panel) => tx.focus_when_shown(format!("wui-tab-{}", panel.key()), true),
            Origin::Toolbar => focus_live_trigger(tx),
            Origin::Menu => tx.focus_when_shown("wui-menu-compose", true),
        }
        tx.instant();
    }

    fn commit(self, s: &mut Studio, tx: &mut Tx, target: DropTarget) {
        if !self.owns(s) {
            return;
        }
        if s.automation.active()
            || s.workspace.lower.current().revision() != self.revision
            || !s.workspace.lower.place(self.source, target)
        {
            self.cancel(s, tx);
            s.notice = "Layout changed · choose a destination again".into();
            return;
        }
        finish(s, self.source, tx);
    }

    fn focus(self, s: &mut Studio, tx: &mut Tx, cell: Choice, keyboard: bool) {
        if !self.owns(s) {
            return;
        }
        if let Some(chooser) = &mut s.workspace.docking {
            chooser.cursor = Some(cell.target);
        }
        tx.focus(cell.key(), keyboard);
        if keyboard {
            tx.scroll_into_view_in(DIALOG, cell.key());
        }
        tx.instant();
    }

    pub(super) fn view(self, s: &Studio, p: &Palette, w: f32, h: f32, bar: f32) -> El {
        let host = &s.workspace.lower;
        let size = [w, (h - bar).max(1.)];
        let Some((solution, _, _)) = host.solution(size[0], size[1]) else {
            return el();
        };
        let mut panes: Vec<_> = solution.panels.iter().filter(|pane| pane.active).collect();
        panes.sort_by(|a, b| {
            a.rect
                .y()
                .total_cmp(&b.rect.y())
                .then_with(|| a.rect.x().total_cmp(&b.rect.x()))
        });
        let u = p.scale;
        let mut cells = Vec::new();
        let mut rows = col();
        let mut count = 0;
        for pane in panes {
            let Some(panel) = Compose::panel(pane.panel) else {
                continue;
            };
            let destination = if panel == self.source {
                "This stack"
            } else {
                panel.title()
            };
            let start = cells.len();
            let mut line = row()
                .h(36. * u)
                .min_h(36. * u)
                .center_y()
                .gap(5. * u)
                .child(
                    row()
                        .w(106. * u)
                        .child(p.label(destination, 12., 600., p.ink)),
                );
            for (column, (label, kind)) in ZONES.into_iter().enumerate() {
                let target = DropTarget {
                    window: WindowId::MAIN,
                    group: pane.group,
                    kind,
                };
                if !host.can_place(self.source, target) {
                    line = line.child(el().w(58. * u));
                    continue;
                }
                let cell = Choice { target, column };
                cells.push(cell);
                let name = if kind == DropZoneKind::Center {
                    format!("Stack {} with {destination}", self.source.title())
                } else {
                    format!("Split {} · {label} · {destination}", self.source.title())
                };
                line = line.child(
                    p.control_tx(
                        &cell.key(),
                        label,
                        58.,
                        self.cursor == Some(target),
                        move |s, tx| self.commit(s, tx, target),
                    )
                    .label(name.clone())
                    .help(name)
                    .on_hover_change(move |s: &mut Studio, inside, tx| {
                        if inside {
                            self.focus(s, tx, cell, false);
                        }
                    }),
                );
            }
            if cells.len() > start {
                rows = rows.child(line);
                count += 1;
            }
        }
        let Some(first) = cells
            .iter()
            .find(|c| c.target.kind == DropZoneKind::Edge(DropEdge::Bottom))
            .copied()
        else {
            return el();
        };
        let cursor = self.cursor.unwrap_or(first.target);
        let list_h = (36. * u * count as f32).min((size[1] - 86. * u).max(36. * u));
        let map = w >= 616. * u;
        let width = if map { 602. * u } else { (460. * u).min(w) };
        // A 150-point bottom slot leaves 96 below the strip. Keep one full
        // destination row and both text rows; yield the vertical margins first.
        let content_h = list_h + (32. + 24.) * u;
        let padding_y = ((size[1] - content_h) * 0.5).clamp(0., 10. * u);
        let height = content_h + 2. * padding_y;
        let list = col()
            .key("compose-destinations")
            .size(436. * u, list_h)
            .scroll(ScrollSpec::default())
            .child(rows);
        let mut body = row().center_y().gap(8. * u).child(list);
        if width < 460. * u {
            body = row()
                .size(width - 20. * u, list_h)
                .scroll_x()
                .child(body.min_w(436. * u));
        }
        let mut hint = "Arrows choose · Enter places · Esc cancels";
        if let Some((preview, pw, ph)) = host.placement_preview(self.source, cursor, size) {
            if pw > size[0] || ph > size[1] {
                hint = "Scroll to see all panes after this move · Esc cancels";
            }
            if map {
                let (mw, mh) = (134. * u, list_h.min(86. * u));
                let mut diagram = el().key("compose-move-preview").size(mw, mh).a11y_hidden();
                for pane in preview.panels.iter().filter(|pane| pane.active) {
                    let Some(panel) = Compose::panel(pane.panel) else {
                        continue;
                    };
                    let r = pane.rect;
                    diagram = diagram.child(
                        el().key(format!("compose-preview-{}", panel.key()))
                            .absolute(r.x() as f32 * mw / pw, r.y() as f32 * mh / ph)
                            .size(
                                (r.width() as f32 * mw / pw - 2.).max(1.),
                                (r.height() as f32 * mh / ph - 2.).max(1.),
                            )
                            .radius(2.)
                            .fill(if panel == self.source {
                                p.accent
                            } else {
                                p.grid
                            }),
                    );
                }
                body = body.child(diagram);
            }
        }
        let title = format!("Move {} · split or stack", self.source.title());
        col()
            .key(DIALOG)
            .role("dialog")
            .label(title.clone())
            .a11y_modal()
            .modal_tx(true, move |s: &mut Studio, tx| self.cancel(s, tx))
            .size(width, height)
            .absolute((w - width) * 0.5, bar + ((size[1] - height) * 0.5).max(0.))
            .px(10. * u)
            .py(padding_y)
            .fill(p.panel)
            .border(1., p.accent)
            .radius(6.)
            .child(
                row()
                    .h(32. * u)
                    .center_y()
                    .child(p.label(title, 13., 650., p.ink))
                    .child(rune::spacer())
                    .child(p.control_tx(
                        "compose-move-cancel",
                        "Cancel",
                        72.,
                        false,
                        move |s, tx| self.cancel(s, tx),
                    )),
            )
            .child(body)
            .child(
                row()
                    .h(24. * u)
                    .center_y()
                    .child(p.label(hint, 12., 500., p.dim)),
            )
            .on_mount(move |s: &mut Studio, tx| self.focus(s, tx, first, true))
            .on_key_preview(move |s: &mut Studio, ev, tx| {
                if !self.owns(s) || ev.mods.alt || ev.mods.cmd || ev.mods.ctrl || ev.mods.logo {
                    return false;
                }
                if ev.key == Key::Escape {
                    self.cancel(s, tx);
                    return true;
                }
                let Some(i) = cells
                    .iter()
                    .position(|c| tx.focused() == Some(c.key().as_str()))
                else {
                    return false;
                };
                if ev.key == Key::Enter || matches!(&ev.key, Key::Text(k) if k == " ") {
                    self.commit(s, tx, cells[i].target);
                    return true;
                }
                if let Some(cell) = navigate(&cells, i, &ev.key, ev.mods.shift) {
                    self.focus(s, tx, cell, true);
                    return true;
                }
                false
            })
    }
}
