//! The arrangement has room for one editor stop. Each visible control registers
//! its own semantic action while building the toolbar; no tree inspection or
//! duplicated draft arithmetic. Full Devices and floats retain direct focus.
use super::Studio;
use rune::{Color, El, Key, Tx};
use std::{cell::RefCell, rc::Rc};

pub(super) const ROOT: &str = "forge-editor";

fn docked(s: &Studio) -> bool {
    s.forge_docked() && s.forge.editor.is_some()
}

/// The dock has a single keyboard stop. A detent can deliberately retarget
/// within it, but trackpad scrolling must stay on the selected control.
pub(super) fn wheel_target(s: &Studio, tx: &Tx, key: &str, precise: bool) -> bool {
    tx.focused() == Some(key)
        || (docked(s)
            && tx.focused() == Some(ROOT)
            && (!precise || s.forge.dock_cursor.as_deref() == Some(key)))
}

pub(super) fn focus(s: &mut Studio, tx: &mut Tx, key: impl Into<String>) {
    s.forge.controls.wheel = None;
    let key = key.into();
    if docked(s) {
        tx.focus(ROOT, true);
        tx.scroll_into_view(key.clone());
        // The editor and keyboard have their own scroll regions. Reveal the
        // corresponding edge of the enclosing short Compose pane as well.
        #[cfg(feature = "workspace-experimental")]
        if crate::workspace::mounted(s, crate::workspace::Panel::Forge) {
            tx.scroll_into_view_in("bottom-slot", "compose-pane-forge");
            match key.as_str() {
                "forge-keybed-toggle" => tx.scroll_to_bottom_instant("compose-forge-scroll"),
                k if k.starts_with("forge-env-select-") => {
                    tx.scroll_to_bottom_instant("compose-forge-scroll")
                }
                "forge-apply" | "forge-cancel" | "forge-compare" | "forge-audition"
                | "forge-tab-Sound" | "forge-tab-Matrix" | "forge-tab-Perform"
                | "instrument-play" | "instrument-shape" | "instrument-design" => {
                    tx.scroll_to_y("compose-forge-scroll", 0.)
                }
                _ => {}
            }
        }
        s.forge.dock_cursor = Some(key);
    } else {
        tx.focus(key, true);
    }
    tx.instant();
}

#[derive(Clone, Copy)]
pub(super) enum Gesture {
    Press,
    Step(i32, bool),
    Reset,
    Page(isize),
}

type Action = Box<dyn Fn(&mut Studio, Gesture, &mut Tx)>;
type Select = Box<dyn Fn(&mut Studio)>;

struct Item {
    key: String,
    act: Action,
}

#[derive(Default)]
struct Ring {
    items: Vec<Item>,
    anchors: Vec<(String, Select)>,
}

impl Ring {
    fn index(&self, key: &str) -> Option<usize> {
        self.items.iter().position(|item| item.key == key)
    }

    fn navigate(&self, s: &mut Studio, tx: &mut Tx, i: usize) {
        let key = &self.items[i].key;
        if let Some((_, select)) = self.anchors.iter().find(|(k, _)| k == key) {
            select(s);
        }
        focus(s, tx, key);
        // Cohesive sections are taller than a docked viewport: the ring must
        // never adjust a control the musician cannot see, so selection
        // scrolls the target into view first. Minimal-edge rather than
        // centred reveal: centring clamps against the content edges of a
        // tall page, leaving targets near the top partially hidden behind
        // the editor chrome.
        tx.scroll_into_view(key.clone());
    }

    fn handle(&self, s: &mut Studio, tx: &mut Tx, key: &Key, fine: bool, fallback: usize) -> bool {
        let i = s
            .forge
            .dock_cursor
            .as_deref()
            .and_then(|k| self.index(k))
            .unwrap_or(fallback);
        let item_key = self.items[i].key.clone();
        let item = &self.items[i];
        let n = self.items.len();
        match key {
            Key::Left => self.navigate(s, tx, (i + n - 1) % n),
            Key::Right => self.navigate(s, tx, (i + 1) % n),
            Key::Home => self.navigate(s, tx, 0),
            Key::End => self.navigate(s, tx, n - 1),
            Key::Enter => {
                if !tx.key_repeat() {
                    (item.act)(s, Gesture::Press, tx);
                }
            }
            Key::Up => (item.act)(s, Gesture::Step(1, fine), tx),
            Key::Down => (item.act)(s, Gesture::Step(-1, fine), tx),
            Key::Delete => (item.act)(s, Gesture::Reset, tx),
            Key::PageUp | Key::PageDown => {
                let delta = if *key == Key::PageUp { -1 } else { 1 };
                (item.act)(s, Gesture::Page(delta), tx);
            }
            _ => return false,
        }
        // Activation can move or reflow the cursor without any navigation:
        // a matrix route row appearing pushes the add button down, a page
        // gesture roves the cursor across a cohesive section — stranding the
        // ring on a control the musician can no longer see. Reveal requests
        // follow their target through the reflow springs, so re-issue for
        // the post-action cursor after acting keys; a visible target makes
        // it a no-op. Navigation keys are excluded: they reveal their new
        // target themselves, and re-issuing for another control would pull
        // the scroll back.
        if !matches!(key, Key::Left | Key::Right | Key::Home | Key::End) {
            let cursor = s.forge.dock_cursor.clone().unwrap_or(item_key);
            tx.scroll_into_view(cursor);
        }
        tx.instant();
        true
    }
}

pub(super) struct Dock {
    ring: Option<RefCell<Ring>>,
    cursor: String,
    fallback: &'static str,
    ink: Color,
}

impl Dock {
    pub(super) fn new(s: &Studio, fallback: &'static str, ink: Color) -> Self {
        Self {
            ring: docked(s).then(RefCell::default),
            cursor: s
                .forge
                .dock_cursor
                .as_deref()
                .unwrap_or(fallback)
                .to_owned(),
            fallback,
            ink,
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.ring.is_some()
    }

    pub(super) fn on_select(&self, key: impl Into<String>, action: impl Fn(&mut Studio) + 'static) {
        if let Some(ring) = &self.ring {
            ring.borrow_mut()
                .anchors
                .push((key.into(), Box::new(action)));
        }
    }

    pub(super) fn bind(
        &self,
        face: El,
        key: impl Into<String>,
        action: impl Fn(&mut Studio, Gesture, &mut Tx) + 'static,
    ) -> El {
        let Some(ring) = &self.ring else { return face };
        let key = key.into();
        let selected = key == self.cursor;
        ring.borrow_mut().items.push(Item {
            key,
            act: Box::new(action),
        });
        let face = face.focusable(false).focus_selected(selected);
        if selected {
            face.focus_ring_for(ROOT, 2., 1., self.ink)
        } else {
            face
        }
    }

    pub(super) fn button(
        &self,
        face: El,
        key: impl Into<String>,
        action: impl Fn(&mut Studio, &mut Tx) + 'static,
    ) -> El {
        let key = key.into();
        let pressed = key.clone();
        let action = Rc::new(action);
        let click = action.clone();
        let face = face
            .press_on_return()
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if docked(s) {
                    focus(s, tx, &pressed);
                }
                click(s, tx);
                tx.instant();
            });
        self.bind(face, key, move |s, gesture, tx| {
            if matches!(gesture, Gesture::Press) {
                action(s, tx);
            }
        })
    }

    pub(super) fn finish(self, panel: El) -> El {
        let Some(ring) = self.ring else { return panel };
        let ring = ring.into_inner();
        // The current tab is always enabled, including during a pending print.
        let Some(fallback) = ring.index(self.fallback) else {
            return panel;
        };
        let selected = ring.index(&self.cursor);
        let mut panel = panel
            .role("toolbar")
            .label("Forge patch editor")
            .on_focus_lost(|s: &mut Studio, _| s.forge.controls.wheel = None)
            .help("Left and Right move, Enter activates, Up and Down adjust, Delete resets. Tab leaves the editor.")
            .focusable(true)
            .active_descendant(ring.items[selected.unwrap_or(fallback)].key.clone());
        if selected.is_none() {
            // Resize or removal hid the previous control. Keep focus visible
            // until the next selection, with the current tab as the anchor.
            panel = panel.focus_ring(2., -2., self.ink);
        }
        panel.on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.logo || ev.mods.alt || !docked(s) {
                return false;
            }
            // While the preset picker is open it is the surface's keyboard
            // context: arrows must reach its search field and rows as
            // canonical preview steps, not ring adjustments of a control
            // the musician is no longer looking at. Escape egresses and the
            // ring resumes.
            // A mounted numeric editor owns Enter, Home/End, Delete and
            // arrows until submit or cancellation. Never let the enclosing
            // toolbar navigate or change a parameter beneath its text field.
            if s.forge.picker.is_some() || tx.text_focused() {
                return false;
            }
            ring.handle(s, tx, &ev.key, ev.mods.shift, fallback)
        })
    }
}
