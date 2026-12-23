//! The tab strip: host-supplied tabs with their honest state (active target,
//! follow, pin, maximized, modified, disabled), plus the pin/follow/maximize
//! controls for the active tab. Keyboard contract: Left/Right move the
//! roving focus with wrap, Home/End jump, Enter/Space activates. Nothing
//! here binds a global shortcut — keys only act while the strip holds focus.

use super::state::{Action, State, Tab};
use super::{Host, dispatch};
use crate::design::{CAPTION, LABEL, Tokens};
use rune::tok::space::{S1, S2};
use rune::{El, Key, col, row, text};

fn badge(t: Tokens, label: &str, key: String) -> El {
    row()
        .key(key)
        .center()
        .px(S1)
        .h(14.0)
        .radius(3.0)
        .border(1.0, t.stroke)
        .child(text(label).font(CAPTION).color(t.secondary))
}

fn tab_face<S: Host + 'static>(
    state: &State,
    t: Tokens,
    index: usize,
    tab: &Tab,
    focus: usize,
) -> El {
    let active = state.active.as_deref() == Some(tab.key.as_str());
    let focused = focus == index;
    let disabled = tab.disabled.is_some();
    let key = format!("wui-tab-{}", tab.key);
    let mut title_row = row().center_y().gap(S1);
    if tab.modified {
        // Unsaved dot — shape, not a font glyph, so it renders identically
        // on every platform.
        title_row = title_row.child(
            col()
                .key(format!("wui-modified-{}", tab.key))
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(t.accent),
        );
    }
    title_row = title_row.child(text(tab.title.clone()).font(LABEL).color(if disabled {
        t.secondary
    } else if active {
        t.accent
    } else {
        t.text
    }));
    let mut face = col()
        .key(key.clone())
        .role("tab")
        .aria_disabled(disabled)
        .label(tab.title.clone())
        .gap(S1 / 2.0)
        .padding(S2)
        .radius(5.0)
        .border(
            1.0,
            if active {
                t.accent
            } else if focused {
                t.text
            } else {
                t.stroke
            },
        )
        .fill(if active { t.raised } else { t.panel })
        .child(title_row);
    // State badges are host truth, rendered as small honest chips — never
    // invented, hidden when false.
    let mut badges = row().gap(S1);
    let mut any = false;
    if tab.pinned {
        badges = badges.child(badge(t, "pinned", format!("wui-badge-pin-{}", tab.key)));
        any = true;
    }
    if tab.follow {
        badges = badges.child(badge(t, "follow", format!("wui-badge-follow-{}", tab.key)));
        any = true;
    }
    if tab.maximized {
        badges = badges.child(badge(t, "max", format!("wui-badge-max-{}", tab.key)));
        any = true;
    }
    if any {
        face = face.child(badges);
    }
    let help = match &tab.disabled {
        Some(reason) => format!("{} — unavailable: {reason}", tab.title),
        None => format!("{}. Arrows move between tabs, Enter activates.", tab.title),
    };
    face = face.help(help);
    // Identical display names must not collide for assistive tech: when
    // another tab shares the title, the accessible name gains an honest
    // ordinal disambiguator — stable per position, never fabricated.
    let dup = state.tabs.iter().filter(|tb| tb.title == tab.title).count() > 1;
    if dup {
        let nth = state.tabs.iter().take(index + 1).filter(|tb| tb.title == tab.title).count();
        let total = state.tabs.iter().filter(|tb| tb.title == tab.title).count();
        face = face.label(format!("{} ({} of {})", tab.title, nth, total));
    }
    // One interaction path for enabled and disabled tabs alike: the
    // reducer is the single honest gate — ClickTab/ActivateFocused move the
    // roving focus (disabled stays discoverable) but never emit activation
    // for an inert tab.
    //
    // UI01-U12: roving tabindex — the strip is one Tab stop, not one stop
    // per mounted face. Only the roving face is focusable; arrows/Home/End
    // move that single stop (and the width-aware window reveals it), Enter
    // activates, Tab leaves for the next control. Disabled faces remain
    // reachable by roving onto them, still read their reason via help, and
    // never emit on any path.
    let face = t
        .interactive(face)
        .focusable(focused)
        .focus_selected(focused)
        .instant_changes();
    let tab_key = tab.key.clone();
    let focus_key = key.clone();
    face.on_press(move |s: &mut S, tx: &mut rune::Tx| {
        dispatch(s, Action::ClickTab(tab_key.clone()));
        // Pointer entry selects the clicked face as the roving stop too, so
        // the next Tab/arrow key continues from what the pointer chose.
        // Keyboard activation (Space) already sits on the face with keyboard
        // modality; keep that focus and its visible ring untouched.
        if tx.focused() != Some(focus_key.as_str()) {
            tx.focus_when_shown(focus_key.clone(), tx.focus_visible());
        }
    })
    .on_key_preview(move |s: &mut S, ev, tx| {
        if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
            return false;
        }
        let moved = matches!(ev.key, Key::Left | Key::Right | Key::Home | Key::End);
        let handled = match ev.key {
            Key::Left => {
                dispatch(s, Action::MoveFocus(-1));
                true
            }
            Key::Right => {
                dispatch(s, Action::MoveFocus(1));
                true
            }
            Key::Home => {
                dispatch(s, Action::FocusFirst);
                true
            }
            Key::End => {
                dispatch(s, Action::FocusLast);
                true
            }
            Key::Enter => {
                dispatch(s, Action::ActivateFocused);
                true
            }
            _ => false,
        };
        if moved {
            // UIW54: framework focus must follow the roving focus — the
            // width-aware window moves to keep the roving tab mounted,
            // which can unmount the element focus was sitting on. Focus
            // the newly-selected tab explicitly or keyboard traversal
            // dies stranded on a hidden element.
            let st = s.workspace_ui();
            if let Some(tab) = st.tabs.get(st.focus) {
                tx.focus(format!("wui-tab-{}", tab.key), true);
            }
        }
        handled
    })
}

fn state_toggle<S: Host + 'static>(
    t: Tokens,
    label: &str,
    key: &str,
    on: bool,
    action: Action,
) -> El {
    let face = row()
        .key(format!("wui-{key}"))
        .role("button")
        .label(label)
        .center()
        .h(24.0)
        .px(S2)
        .radius(4.0)
        .border(1.0, if on { t.accent } else { t.stroke })
        .fill(if on { t.raised } else { t.panel })
        .child(
            text(label)
                .font(CAPTION)
                .color(if on { t.accent } else { t.secondary }),
        );
    t.interactive(face)
        .press_on_return()
        .on_press(move |s: &mut S| dispatch(s, action.clone()))
}

/// Bounded strip: at most this many tab faces ever mount. Longer strips
/// window around the roving focus — the focused/selected tab is ALWAYS
/// visible (reveal) — and the remainder live behind the overflow selector.
pub const MAX_VISIBLE_TABS: usize = 8;

/// Pure window math, shared by render and tests: the smallest left-shifted
/// window of MAX_VISIBLE_TABS that contains `focus`, clamped to the list.
pub fn visible_window(count: usize, focus: usize) -> (usize, usize) {
    if count <= MAX_VISIBLE_TABS {
        return (0, count);
    }
    let mut start = focus.saturating_sub(MAX_VISIBLE_TABS / 2);
    if start + MAX_VISIBLE_TABS > count {
        start = count - MAX_VISIBLE_TABS;
    }
    (start, (start + MAX_VISIBLE_TABS).min(count))
}

/// Conservative per-tab face width estimate in points: caption text runs
/// ~6.5pt/char, plus padding and one badge-row allowance. Shared by the
/// width-budgeted window so render and tests agree exactly.
pub fn face_width_estimate(tab: &Tab) -> f32 {
    let title = tab.title.chars().count() as f32 * 6.5;
    let badges = if tab.pinned || tab.follow || tab.maximized { 150.0 } else { 0.0 };
    title + badges + 32.0
}

/// Width-aware window (UIW36): the contiguous window contains `focus` and
/// never exceeds either MAX_VISIBLE_TABS or the width budget — sibling
/// toolbar controls are never clipped off-screen. Greedy expansion
/// alternates right then left from the focus; a single oversized tab
/// still mounts alone (focus reveal is never sacrificed).
pub fn visible_window_width(tabs: &[Tab], focus: usize, budget: f32) -> (usize, usize) {
    let count = tabs.len();
    if count == 0 {
        return (0, 0);
    }
    if budget <= 0.0 {
        return visible_window(count, focus);
    }
    let focus = focus.min(count - 1);
    let mut start = focus;
    let mut end = focus + 1;
    let mut used = face_width_estimate(&tabs[focus]);
    loop {
        let can_right = end < count && (end - start) < MAX_VISIBLE_TABS;
        let can_left = start > 0 && (end - start) < MAX_VISIBLE_TABS;
        let right_w = if can_right { face_width_estimate(&tabs[end]) } else { f32::MAX };
        let left_w = if can_left { face_width_estimate(&tabs[start - 1]) } else { f32::MAX };
        // Keep the nearest neighbors visible before admitting more distant
        // tabs. Always taking the right branch starved Piano Roll when
        // Automation was focused, even if eight faces fit comfortably.
        let fits_left = can_left && used + left_w <= budget;
        let fits_right = can_right && used + right_w <= budget;
        if fits_right && (!fits_left || end - focus - 1 <= focus - start) {
            used += right_w;
            end += 1;
        } else if fits_left {
            used += left_w;
            start -= 1;
        } else {
            break;
        }
    }
    (start, end)
}

/// Just the shared tab row for hosts that anchor overflow outside a clipped header.
pub(crate) fn faces<S: Host + 'static>(
    state: &State,
    t: Tokens,
    (win_start, win_end): (usize, usize),
) -> El {
    let mut strip = row()
        .key("wui-strip")
        .role("tablist")
        .label("Workspace tabs")
        .center_y()
        .gap(S2)
        .padding(S2);
    // Passive hosts may rewrite tabs without dispatching a reducer action;
    // clamp focus once for rendering so a stale index never leaves the
    // mounted strip with zero Tab stops.
    let focus = state.focus.min(state.tabs.len().saturating_sub(1));
    // Bounded: only the window mounts inline — keys stable per tab
    // regardless of window position.
    for (index, tab) in state.tabs.iter().enumerate().take(win_end).skip(win_start) {
        strip = strip.child(tab_face::<S>(state, t, index, tab, focus));
    }
    strip
}

/// The strip. Tabs left, active-tab state controls right.
pub fn view<S: Host + 'static>(s: &S, t: Tokens) -> El {
    let state = s.workspace_ui();
    let count = state.tabs.len();
    let focus = state.focus.min(count.saturating_sub(1));
    let (win_start, win_end) = visible_window_width(&state.tabs, focus, state.strip_width);
    let overflowed = (win_end - win_start) < count;
    let mut strip = faces::<S>(state, t, (win_start, win_end));
    // Overflow selector: honest count, pointer + keyboard toggle. Rows
    // inside the selector are pointer-accessible with stable per-tab keys.
    if overflowed {
        let hidden = count - (win_end - win_start);
        strip = strip.child(
            row()
                .key("wui-overflow")
                .focusable(true)
                .role("button")
                .label(format!("show {hidden} hidden tabs"))
                .center()
                .h(24.0)
                .px(S2)
                .radius(4.0)
                .border(1.0, if state.overflow_open { t.accent } else { t.stroke })
                .fill(if state.overflow_open { t.raised } else { t.panel })
                .child(
                    text(format!("+{hidden}"))
                        .font(CAPTION)
                        .color(if state.overflow_open { t.accent } else { t.secondary })
                        .key("wui-overflow-count"),
                )
                .on_press(move |s: &mut S| dispatch(s, Action::ToggleOverflow))
                .on_key_preview(move |s: &mut S, ev, _tx| {
                    if ev.key == Key::Enter {
                        dispatch(s, Action::ToggleOverflow);
                        true
                    } else {
                        false
                    }
                }),
        );
    }
    if let Some(active_key) = state.active.as_ref().filter(|_| S::target_actions()) {
        if let Some(active) = state.tabs.iter().find(|tb| &tb.key == active_key) {
            let mut controls = row().center_y().gap(S1);
            controls = controls.child(state_toggle::<S>(
                t,
                "Pin",
                "pin",
                active.pinned,
                Action::TogglePin,
            ));
            controls = controls.child(state_toggle::<S>(
                t,
                "Follow",
                "follow",
                active.follow,
                Action::ToggleFollow,
            ));
            controls = controls.child(state_toggle::<S>(
                t,
                "Maximize",
                "maximize",
                active.maximized,
                Action::ToggleMaximize,
            ));
            strip = strip
                .child(col().grow(1.0))
                .child(col().key("wui-active-controls").child(controls));
        }
    }
    // Overflow expansion: the tabs OUTSIDE the window, each activatable
    // by pointer and keyboard with stable keys. Selecting one keys the
    // roving focus — which moves the window — so focus is never lost.
    if overflowed && state.overflow_open {
        let mut list = col()
            .key("wui-overflow-list")
            .role("listbox")
            .label("hidden tabs")
            .gap(S1)
            .on_key_preview(move |s: &mut S, ev, tx| {
                if ev.key == Key::Escape {
                    // Keyboard handoff back: close and return focus to
                    // the overflow trigger — never leave focus stranded
                    // inside an unmounted list.
                    dispatch(s, Action::ToggleOverflow);
                    tx.focus("wui-overflow", true);
                    true
                } else {
                    false
                }
            });
        for (index, tab) in state.tabs.iter().enumerate() {
            if index >= win_start && index < win_end {
                continue; // visible inline — not duplicated in the selector
            }
            let tab_key = tab.key.clone();
            let tab_key2 = tab.key.clone();
            let disabled = tab.disabled.is_some();
            list = list.child(
                row()
                    .key(format!("wui-of-{}", tab.key))
                    .focusable(true)
                    .role("option")
                    .label(tab.title.clone())
                    .child(
                        text(tab.title.clone())
                            .font(CAPTION)
                            .color(if disabled { t.secondary } else { t.text })
                            .key(format!("wui-of-label-{}", tab.key)),
                    )
                    .on_press(move |s: &mut S| dispatch(s, Action::ClickTab(tab_key.clone())))
                    .on_key_preview(move |s: &mut S, ev, _tx| {
                        // UIW48: Enter activates THIS row's tab — pointer
                        // parity. (Previously ActivateFocused fired the
                        // strip's roving focus instead: a hidden row's
                        // Enter could activate a different, visible tab.)
                        if ev.key == Key::Enter {
                            dispatch(s, Action::ClickTab(tab_key2.clone()));
                            true
                        } else {
                            false
                        }
                    }),
            );
        }
        return col().key("wui-strip-wrap").child(strip).child(list);
    }
    strip
}
