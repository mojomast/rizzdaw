//! Application menus: a menu bar of anchored dropdown overlays consolidating
//! what used to be scattered chrome buttons.
//!
//! Design, distilled from the menubar-model desktop DAWs (Bitwig, Live 12's
//! integrated menu bar) and keyboard-first productivity apps (Linear, VS
//! Code):
//!
//! - One level of hierarchy, sections split by separators only: screen
//!   readers treat anything that is not an item, group or separator as noise
//!   (WAI-ARIA `menu` role contract).
//! - Every item shows its shortcut in a trailing dim column, so picking from
//!   the menu today teaches the key for tomorrow.
//! - Toggles are `menuitemcheckbox` and pages `menuitemradio` with real
//!   checked state; inapplicable actions stay visible but unavailable
//!   (`aria-disabled`, still focusable) so their existence is discoverable.
//! - Arrows move focus (wrapping), Enter/Space activates, Escape or a click
//!   outside light-dismisses and focus returns to the trigger. Left/Right
//!   walk the menu bar itself.
//! - Long menus (View carries every workspace and tool page) fit the window
//!   and scroll, rather than growing columns or nested submenus.
use super::{Page, Palette, Studio, commands, session, tracks::Create};
use rizzdaw_rune::design::{Accent, Direction, tooltip_keys};
use rune::{Align, Color, El, HasPopup, Key, KeyEvent, Side, Transition, Tx, el};
use std::cell::Cell;

const ROW: f32 = 28.;
const SEP: f32 = 9.;
const PAD: f32 = 6.;
const WIDTH: f32 = 252.;
const APPEARANCE_WIDTH: f32 = 218.;
const BAR_H: f32 = 32.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    File,
    Edit,
    View,
    Transport,
    Help,
    /// Anchored to Arrange, not a sixth menu-bar trigger.
    AddTrack,
}

const MENUS: [(Menu, &str); 5] = [
    (Menu::File, "File"),
    (Menu::Edit, "Edit"),
    (Menu::View, "View"),
    (Menu::Transport, "Transport"),
    (Menu::Help, "Help"),
];

/// Trigger widths in unscaled points, in [`MENUS`] order.
const TRIGGER_W: [f32; 5] = [46., 44., 50., 80., 48.];

/// Trigger rectangles `[x0, y0, x1, y1]` in scaled window points, sharing the
/// bar's layout math with the scrim's press hit-test so a press landing on a
/// trigger while a menu is open switches instead of merely dismissing.
fn trigger_rects(u: f32, zoom: f32) -> [(Menu, [f32; 4]); 5] {
    // The Mac titlebar buttons occupy native points, independent of Studio's
    // interface density. Convert their clearance to Rune window coordinates.
    let mut x = if cfg!(target_os = "macos") {
        76. / zoom
    } else {
        8. * u
    };
    let mut out = [(Menu::File, [0.; 4]); 5];
    for (i, (menu, _)) in MENUS.into_iter().enumerate() {
        let w = TRIGGER_W[i] * u;
        out[i] = (menu, [x, 0., x + w, BAR_H * u]);
        x += w + 2. * u;
    }
    out
}

fn menu_name(menu: Menu) -> &'static str {
    MENUS
        .into_iter()
        .find(|(m, _)| *m == menu)
        .map(|(_, n)| n)
        .unwrap_or("Add Track")
}

pub(super) const ADD_TRACK_TRIGGER: &str = "arrange-add-track";

fn trigger_key(menu: Menu) -> String {
    if menu == Menu::AddTrack {
        return ADD_TRACK_TRIGGER.into();
    }
    format!("menu-{}", menu_name(menu).to_ascii_lowercase())
}

pub struct State {
    open: Option<Menu>,
    /// First transfer of input ownership, including an Alt/F10 menu walk.
    input_until: std::time::Instant,
    /// Keyboard/hover highlight position within the open menu's items.
    hot: usize,
    /// Pixel scroll offset of a menu taller than its window-fitted height.
    scroll: f32,
    /// Viewport height the last layout pass gave the open menu, for
    /// scroll-into-view during keyboard navigation. Mirrors the arrangement's
    /// `visible_rows` write-during-layout pattern.
    viewport: Cell<f32>,
    /// View → Appearance's flyout is open.
    appearance: bool,
    /// Keyboard/hover highlight within the Appearance flyout.
    appearance_hot: usize,
    /// Opening came from a keyboard menu-bar walk/mnemonic, so focus belongs
    /// on the trigger with a visible ring rather than being stolen by the
    /// first menu item's mount behavior.
    trigger_focus: bool,
    /// Trigger position while the menu bar itself is active after an Alt tap.
    bar_hot: usize,
    /// Alt is down and no non-modifier key has chorded with it yet.
    alt_tap: bool,
    /// Windows-style access-key mode: Alt was tapped, a trigger has the focus
    /// ring, and bare F/E/V/T/H letters open their menus.
    menu_keys: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: None,
            input_until: std::time::Instant::now(),
            hot: 0,
            scroll: 0.,
            viewport: Cell::new(200.),
            appearance: false,
            appearance_hot: 0,
            trigger_focus: false,
            bar_hot: 0,
            alt_tap: false,
            menu_keys: false,
        }
    }
}

impl State {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
    pub fn access_keys_active(&self) -> bool {
        self.menu_keys
    }
    pub(super) fn input_cutoff(&self) -> Option<std::time::Instant> {
        (self.is_open() || self.access_keys_active()).then_some(self.input_until)
    }
    pub fn close(&mut self) {
        self.open = None;
        self.appearance = false;
        self.trigger_focus = false;
        self.alt_tap = false;
        self.menu_keys = false;
    }
}

fn claim_input(s: &mut Studio) -> std::time::Instant {
    if let Some(cutoff) = s.menus.input_cutoff() {
        return cutoff;
    }
    let cutoff = std::time::Instant::now();
    if s.performance_take.recording() && s.midiin.monitor {
        // Release live owners now. A typing key-up under the menu must not
        // send to an ineligible voice and cancel the whole take. Keep the
        // device queue intact for the recording-only snapshot.
        s.song.ctl.panic_monitor();
        crate::typing::clear_owners(s, cutoff);
        crate::midiin::clear_replay(s);
        s.midiin.menu_gap = Some(cutoff);
    }
    cutoff
}

pub fn open(s: &mut Studio, menu: Menu) {
    if s.prompt.is_none()
        && s.forge.replace.is_none()
        && !s.commands.is_open()
        && !s.dock.modal()
        && !s.link.open
    {
        let bar_hot = MENUS.iter().position(|(m, _)| *m == menu).unwrap_or(0);
        let input_until = claim_input(s);
        s.menus = State {
            open: Some(menu),
            input_until,
            bar_hot,
            ..Default::default()
        };
    }
}

/// Open a menu as the Windows access-key pattern does: the trigger owns
/// keyboard focus and shows its ring. Pointer opening keeps the historical
/// behavior of highlighting the first item without a ring.
pub fn open_keyboard(s: &mut Studio, tx: &mut Tx, menu: Menu) {
    open(s, menu);
    if s.menus.open == Some(menu) {
        s.menus.trigger_focus = true;
        s.menus.menu_keys = false;
        tx.focus(trigger_key(menu), true);
        tx.instant();
    }
}

/// Focus a menu-bar trigger without opening it. This is the state a bare Alt
/// tap enters on Windows: letters are now menu access keys rather than text.
fn focus_trigger(s: &mut Studio, tx: &mut Tx, index: usize) {
    if s.prompt.is_some()
        || s.forge.replace.is_some()
        || s.commands.is_open()
        || s.dock.modal()
        || s.link.open
    {
        return;
    }
    let index = index % MENUS.len();
    s.menus.input_until = claim_input(s);
    s.menus.bar_hot = index;
    s.menus.menu_keys = true;
    tx.focus(trigger_key(MENUS[index].0), true);
    tx.instant();
}

fn menu_for_letter(letter: char) -> Option<Menu> {
    MENUS
        .into_iter()
        .find(|(_, name)| {
            name.chars()
                .next()
                .is_some_and(|c| c.eq_ignore_ascii_case(&letter))
        })
        .map(|(menu, _)| menu)
}

fn bar_walk(s: &mut Studio, tx: &mut Tx, menu: Menu, dir: isize) {
    let Some(pos) = MENUS.iter().position(|(m, _)| *m == menu) else {
        return;
    };
    let n = MENUS.len() as isize;
    let (next, _) = MENUS[(pos as isize + dir).rem_euclid(n) as usize];
    open_keyboard(s, tx, next);
}

fn alt_letter(event: &KeyEvent) -> Option<char> {
    if !event.mods.alt || event.mods.cmd || event.mods.ctrl || event.mods.logo {
        return None;
    }
    match &event.key {
        Key::Text(text) => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphabetic() => Some(c.to_ascii_lowercase()),
                _ => None,
            }
        }
        Key::Command(c) if c.is_ascii_alphabetic() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

fn text_letter(event: &KeyEvent) -> Option<char> {
    if event.mods.alt || event.mods.cmd || event.mods.ctrl || event.mods.logo {
        return None;
    }
    match &event.key {
        Key::Text(text) => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphabetic() => Some(c.to_ascii_lowercase()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn is_alt_modifier(key: &Key) -> bool {
    matches!(
        key,
        Key::Modifier {
            modifier: rune::Modifier::AltLeft | rune::Modifier::AltRight,
            ..
        }
    )
}

/// Windows-style menu access keys. Three related sequences are supported:
///
/// * `Alt+F` (or E/V/T/H) opens that menu immediately;
/// * tapping and releasing `Alt` or pressing `F10` focuses the menu bar with
///   a visible ring, after which bare `F`/`E`/`V`/`T`/`H` opens a menu and
///   arrows move between triggers;
/// * once a menu is open, bare letters activate matching items (handled by
///   the popup key layer below).
///
/// Alt+digit page shortcuts remain untouched: chorded keys cancel the tap
/// candidate, so releasing Alt after Alt+3 does not unexpectedly focus the
/// menu bar.
pub fn keyboard(s: &mut Studio, event: &KeyEvent, tx: &mut Tx) -> bool {
    if let Key::Modifier { pressed, .. } = event.key
        && is_alt_modifier(&event.key)
    {
        if pressed {
            // A press only becomes a tap if no non-modifier key arrives before
            // release. Do not consume it: there is no visible transition yet.
            s.menus.alt_tap = true;
            return false;
        }
        let was_tap = s.menus.alt_tap;
        s.menus.alt_tap = false;
        if tx.key_inferred() {
            return false;
        }
        if was_tap {
            if s.menus.is_open() {
                dismiss(s, tx, true);
            } else {
                focus_trigger(s, tx, s.menus.bar_hot);
            }
            return true;
        }
        return false;
    }

    // Any non-modifier key makes the held Alt a chord rather than a tap. The
    // chord itself is handled below only when it is a menu letter; otherwise
    // it falls through to the app's existing shortcuts (notably Alt+digit).
    if s.menus.alt_tap && !matches!(event.key, Key::Modifier { .. }) {
        s.menus.alt_tap = false;
    }

    if let Key::Function(10) = event.key
        && event.mods == rune::Mods::NONE
    {
        if s.menus.is_open() {
            dismiss(s, tx, true);
        } else {
            focus_trigger(s, tx, s.menus.bar_hot);
        }
        return true;
    }

    if let Some(letter) = alt_letter(event)
        && let Some(menu) = menu_for_letter(letter)
    {
        open_keyboard(s, tx, menu);
        return s.menus.open == Some(menu);
    }

    if s.menus.menu_keys && !s.menus.is_open() {
        // Clicking or tabbing away from the menu bar cancels access-key mode,
        // as it does in native Windows menu bars. Without this check an Alt
        // tap followed by a click in the arrangement would keep swallowing
        // bare F/E/V/T/H letters long after the bar had visibly lost focus.
        let trigger_focused = tx.focused().is_some_and(|focused| {
            MENUS
                .into_iter()
                .any(|(menu, _)| trigger_key(menu) == focused)
        });
        if !trigger_focused {
            release_input(s, tx);
            return false;
        }
        match event.key {
            Key::Escape => {
                release_input(s, tx);
                return true;
            }
            Key::Left | Key::Right => {
                let dir = if event.key == Key::Left { -1 } else { 1 };
                let n = MENUS.len() as isize;
                let next = (s.menus.bar_hot as isize + dir).rem_euclid(n) as usize;
                focus_trigger(s, tx, next);
                return true;
            }
            Key::Enter | Key::Down => {
                open_keyboard(s, tx, MENUS[s.menus.bar_hot].0);
                return true;
            }
            Key::Text(ref text) if text == " " => {
                open_keyboard(s, tx, MENUS[s.menus.bar_hot].0);
                return true;
            }
            Key::Text(_) | Key::Command(_) => {
                if let Some(letter) = text_letter(event)
                    && let Some(menu) = menu_for_letter(letter)
                {
                    open_keyboard(s, tx, menu);
                    return true;
                }
                // Not a menu access key: leave access-key mode and let the key
                // keep its ordinary meaning.
                release_input(s, tx);
            }
            _ => {
                release_input(s, tx);
            }
        }
    }
    false
}

fn release_input(s: &mut Studio, tx: &Tx) {
    let cutoff = s.menus.input_cutoff();
    s.menus.close();
    if let Some(cutoff) = cutoff {
        crate::performance_take::resume_after_menu(s, tx, cutoff);
    }
}

fn toggle(s: &mut Studio, tx: &mut Tx, menu: Menu) {
    if s.menus.open == Some(menu) {
        release_input(s, tx);
    } else {
        open(s, menu);
    }
    tx.instant();
}

pub(super) fn add_track_button(s: &Studio, p: &Palette) -> El {
    let u = p.scale;
    let shown = s.menus.open == Some(Menu::AddTrack);
    let mut trigger = el()
        .key(trigger_key(Menu::AddTrack))
        .role("button")
        .label("Add Track")
        .focusable(true)
        .expanded(shown)
        .has_popup(HasPopup::Menu)
        .size(96. * u, 24. * u)
        .center()
        .radius(4. * u)
        .fill(if shown {
            p.accent
        } else {
            p.accent.alpha(0.14)
        })
        .hover_fill(if shown {
            p.accent
        } else {
            p.accent.alpha(0.25)
        })
        .focus_ring(2., 1., p.accent)
        // Handle these before the containing arrangement can seek or change lanes.
        .on_key(|s: &mut Studio, event, tx| {
            if event.mods == rune::Mods::NONE && matches!(event.key, Key::Enter | Key::Down) {
                open(s, Menu::AddTrack);
                tx.instant();
                return true;
            }
            false
        })
        .on_press(|s: &mut Studio, tx: &mut Tx| toggle(s, tx, Menu::AddTrack))
        .child(p.label(
            "+ Add Track ▾",
            12.,
            650.,
            if shown { p.bg } else { p.accent },
        ));
    if shown {
        trigger = trigger.controls("menu-popup");
    }
    trigger
}

enum Role {
    Action,
    Check(bool),
    Radio(bool),
}

struct Item {
    key: &'static str,
    label: String,
    shortcut: &'static str,
    role: Role,
    enabled: bool,
    /// Accent choices carry a trailing swatch so hue selection is visible
    /// rather than a list of abstract color names.
    swatch: Option<Color>,
}

enum Entry {
    Item(Item),
    Separator,
}

impl Entry {
    fn item(
        key: &'static str,
        label: impl Into<String>,
        shortcut: &'static str,
        enabled: bool,
    ) -> Self {
        Entry::Item(Item {
            key,
            label: label.into(),
            shortcut,
            role: Role::Action,
            enabled,
            swatch: None,
        })
    }
    fn check(
        key: &'static str,
        label: impl Into<String>,
        shortcut: &'static str,
        on: bool,
    ) -> Self {
        Entry::Item(Item {
            key,
            label: label.into(),
            shortcut,
            role: Role::Check(on),
            enabled: true,
            swatch: None,
        })
    }
    fn radio(
        key: &'static str,
        label: impl Into<String>,
        shortcut: &'static str,
        on: bool,
    ) -> Self {
        Entry::Item(Item {
            key,
            label: label.into(),
            shortcut,
            role: Role::Radio(on),
            enabled: true,
            swatch: None,
        })
    }
}

/// Display names double as wayfinding labels in the strip below the header.
pub fn page_name(page: Page) -> &'static str {
    match page {
        Page::Arrange => "Arrange",
        Page::Mixer => "Mixer",
        Page::Devices => "Devices",
        Page::Edit => "Edit",
        Page::Notes => "MIDI notes",
        Page::Drums => "Drums",
        Page::Browser => "Browser",
        Page::Routing => "Mix Map",
        Page::Sampler => "Sampler",
        Page::Output => "Export",
        Page::Automation => "Automation",
        Page::Stretch => "Stretch",
        Page::Bounce => "Bounce",
        Page::Comp => "Comp",
        Page::Relink => "Relink",
        Page::Record => "Record",
        Page::Plugins => "Plugins",
        Page::Tracks => "Tracks",
        Page::Settings => "Settings",
        Page::Ideas => "Ideas",
        Page::TakeCompare => "Take compare",
    }
}

/// The page navigation entries shared by the View menu. Active state mirrors
/// the workspace tab logic the menus replace: mixer, devices and browser are
/// zone toggles in the unified window, everything else is a full page.
fn pages(s: &Studio) -> Vec<(&'static str, Page, &'static str, bool)> {
    use super::layout::BottomTab;
    let zone = |tab: BottomTab, page: Page| {
        (s.page == Page::Arrange && s.layout.bottom_open && s.layout.bottom_tab == tab)
            || s.page == page
    };
    [
        ("arrange", Page::Arrange, "Ctrl+1", s.page == Page::Arrange),
        (
            "mixer",
            Page::Mixer,
            "Ctrl+2",
            zone(BottomTab::Mixer, Page::Mixer),
        ),
        (
            "devices",
            Page::Devices,
            "Ctrl+3",
            zone(BottomTab::Devices, Page::Devices),
        ),
        ("edit", Page::Edit, "Ctrl+4", s.page == Page::Edit),
        ("notes", Page::Notes, "Ctrl+5", s.page == Page::Notes),
        ("drums", Page::Drums, "Ctrl+6", s.page == Page::Drums),
        ("browser", Page::Browser, "Ctrl+7", {
            (s.page == Page::Arrange && s.layout.browser_open) || s.page == Page::Browser
        }),
        ("routing", Page::Routing, "Ctrl+9", s.page == Page::Routing),
        ("sampler", Page::Sampler, "Alt+3", s.page == Page::Sampler),
    ]
    .into_iter()
    .collect()
}

fn append_track_actions(list: &mut Vec<Entry>) {
    list.extend([
        Entry::item("menu-add-audio", commands::ADD_AUDIO, "", true),
        Entry::item("menu-add-forge", commands::ADD_FORGE, "", true),
        #[cfg(feature = "manifold-experimental")]
        Entry::item("menu-add-strings", commands::ADD_STRINGS, "", true),
        Entry::item("menu-add-drums", commands::ADD_DRUMS, "", true),
        Entry::item("menu-add-return", commands::ADD_RETURN, "", true),
    ]);
}

fn entries(s: &Studio, menu: Menu) -> Vec<Entry> {
    use super::commands::{PLAY_PAUSE, PLAY_STOP, playback_name};
    use Entry::Separator as Sep;
    let (item, check, radio) = (Entry::item, Entry::check, Entry::radio);
    match menu {
        Menu::File => {
            let mut list = vec![
                item("new-project", "New project…", "Ctrl+N", true),
                item("open-project", "Open…", "Ctrl+O", true),
            ];
            // Recent projects: name-first rows in recency order (pinned lead),
            // missing files dimmed but still selectable for relocation. Keys
            // are positional — the list is re-rendered from state every frame.
            if !s.layout.recents.entries.is_empty() {
                for (i, entry) in s.layout.recents.entries.iter().take(6).enumerate() {
                    let name = entry
                        .path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .trim_end_matches(".rizz")
                        .to_string();
                    let missing = !entry.path.is_file();
                    let label = format!(
                        "{}{}{}",
                        if entry.pinned { "★ " } else { "" },
                        name,
                        if missing { "  (missing)" } else { "" }
                    );
                    // Keys must be static for the menu machinery; the display
                    // count is capped at six, so a fixed key table suffices.
                    const RECENT_KEYS: [&str; 6] = [
                        "open-recent-0",
                        "open-recent-1",
                        "open-recent-2",
                        "open-recent-3",
                        "open-recent-4",
                        "open-recent-5",
                    ];
                    list.push(Entry::item(RECENT_KEYS[i], label, "", !missing));
                }
                list.push(Entry::item(
                    "clear-recents",
                    "Clear recent projects",
                    "",
                    true,
                ));
            }
            list.push(Sep);
            list.push(item("menu-save", "Save", "Ctrl+S", true));
            list.push(item("save-as", "Save as…", "Ctrl+Shift+S", true));
            list.push(item("save-copy", "Save a copy", "", true));
            list.push(item("collect-save", "Collect and save…", "", true));
            list.push(item("collect-path", "Collect to folder path…", "", true));
            list.push(Sep);
            list.push(item("import", "Import audio…", "Ctrl+I", true));
            list.push(item("menu-import-midi", "Import MIDI file…", "", true));
            list.push(item("export", "Export / output…", "Ctrl+8", true));
            if s.recovery.candidate().is_some() {
                list.push(Sep);
                list.push(item("recover", "Recover autosave", "", true));
            }
            list.push(Sep);
            list.push(item("menu-quit", "Quit application", "Ctrl+Q", true));
            list
        }
        Menu::AddTrack => {
            let mut list = Vec::new();
            append_track_actions(&mut list);
            list.push(Sep);
            #[cfg(feature = "workspace-experimental")]
            list.push(item("menu-grains", commands::OPEN_GRAINS, "", true));
            list.push(item("notes", commands::OPEN_NOTES, "Ctrl+5", true));
            list.push(item("sampler", commands::OPEN_SAMPLER, "Alt+3", true));
            #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
            list.push(item("menu-strings", commands::OPEN_STRINGS, "", true));
            list
        }
        Menu::Edit => {
            let editable = !s.performance_take.active();
            let undo = editable && s.song.ctl.undo_stack().can_undo();
            let redo = editable && s.song.ctl.undo_stack().can_redo();
            let mut list = vec![
                item("edit-undo", "Undo", "Ctrl+Z", undo),
                item("edit-redo", "Redo", "Ctrl+Y", redo),
                Sep,
                item("menu-cut", "Cut", "Ctrl+X", editable),
                item("menu-copy", "Copy", "Ctrl+C", true),
                item("menu-paste", "Paste at playhead", "Ctrl+V", editable),
                item("menu-duplicate", "Duplicate", "Ctrl+D", editable),
                item("menu-delete", "Delete", "Delete", editable),
                item("menu-select-all", "Select all", "Ctrl+A", true),
                Sep,
                item("menu-split", "Split at playhead", "S", editable),
                item("menu-consolidate", "Consolidate clips", "Ctrl+J", editable),
                Sep,
            ];
            append_track_actions(&mut list);
            list
        }
        Menu::View => {
            let mut list: Vec<Entry> = pages(s)
                .into_iter()
                .map(|(key, page, keys, active)| radio(key, page_name(page), keys, active))
                .collect();
            let style = match s.style {
                super::Style::Precision => "Precision",
                super::Style::Instrument => "Instrument",
                super::Style::Minimal => "Minimal",
            };
            // Keep Appearance inside the always-visible portion of this long
            // menu. Putting a flyout parent at the bottom of a scrollable
            // menu would make pointer discovery depend on scrolling first.
            list.push(Entry::item(
                "appearance",
                format!("Appearance: {style}   ›"),
                "",
                true,
            ));
            list.push(Sep);
            for (key, page) in [
                ("automation", Page::Automation),
                ("stretch", Page::Stretch),
                ("menu-bounce-page", Page::Bounce),
                ("comp", Page::Comp),
                ("menu-relink-page", Page::Relink),
                ("record", Page::Record),
                ("plugins", Page::Plugins),
                ("tracks", Page::Tracks),
                ("ideas", Page::Ideas),
                ("settings", Page::Settings),
            ] {
                let keys = if page == Page::Settings {
                    super::commands::SETTINGS_KEYS
                } else {
                    ""
                };
                list.push(radio(key, page_name(page), keys, page == s.page));
            }
            // Keep Ideas and Settings within the initial 620pt viewport.
            #[cfg(feature = "workspace-experimental")]
            {
                list.push(Sep);
                #[cfg(feature = "manifold-experimental")]
                list.push(item("menu-strings", commands::OPEN_STRINGS, "", true));
                list.push(item("menu-grains", commands::OPEN_GRAINS, "", true));
            }
            list.push(Sep);
            list.extend([
                item("menu-zoom-in", "Zoom in", "Ctrl++", s.zoom < 256),
                item("menu-zoom-out", "Zoom out", "Ctrl+−", s.zoom > 1),
                item("menu-zoom-fit", "Fit song", "Ctrl+0", true),
                Sep,
                check("menu-follow", "Follow playhead", "", s.follow),
                check(
                    "menu-overview",
                    "Song overview",
                    "",
                    !s.settings.hide_overview,
                ),
                check(
                    "menu-bottom-panel",
                    "Bottom panel",
                    "Tab",
                    s.page == Page::Arrange && s.layout.bottom_open,
                ),
                check(
                    "menu-inspector",
                    "Clip inspector",
                    "I",
                    s.layout.bottom_open
                        && s.layout.bottom_tab == super::layout::BottomTab::Editor
                        && s.page == Page::Arrange,
                ),
                check(
                    "menu-reduced-motion",
                    "Reduced motion",
                    "",
                    s.settings.reduced,
                ),
            ]);
            list
        }
        Menu::Transport if s.performance_take.recording() => {
            vec![item(
                "menu-play-stop",
                "Stop and review MIDI",
                "Space",
                true,
            )]
        }
        Menu::Transport => vec![
            item(
                "menu-play-stop",
                playback_name(PLAY_STOP, s.playing),
                "Space",
                true,
            ),
            item(
                "menu-play-pause",
                playback_name(PLAY_PAUSE, s.playing),
                "Shift+Space",
                true,
            ),
            item("menu-return", "Return to start", "Home", true),
            Sep,
            check("menu-loop", "Loop", "L", s.song.doc().loop_enabled()),
            Sep,
            item("menu-tempo-up", "Increase tempo", "", true),
            item("menu-tempo-down", "Decrease tempo", "", true),
            item("menu-record", "Record audio…", "Alt+4", true),
        ],
        Menu::Help => vec![
            item("menu-tour", "Quick tour", "", true),
            item("menu-commands", "Command palette…", "Ctrl+K", true),
            item("menu-help", "Keyboard shortcuts", "", true),
            item("menu-styles", "Style gallery…", "", true),
            Sep,
            item("menu-link", "Agent Link / pairing…", "", true),
            item("menu-diagnostics", "Developer diagnostics", "F12", true),
            item("menu-about", "Settings / audio / About…", "", true),
        ],
    }
}

fn swatched(mut entry: Entry, color: Color) -> Entry {
    if let Entry::Item(item) = &mut entry {
        item.swatch = Some(color);
    }
    entry
}

fn accent_key(accent: Accent) -> &'static str {
    match accent {
        Accent::Aqua => "accent-aqua",
        Accent::Violet => "accent-violet",
        Accent::Peach => "accent-peach",
        Accent::Sky => "accent-sky",
        Accent::Rose => "accent-rose",
        Accent::Lime => "accent-lime",
    }
}

fn accent_from_key(key: &str) -> Option<Accent> {
    Accent::ALL
        .into_iter()
        .find(|accent| accent_key(*accent) == key)
}

/// View → Appearance. Directions are radio choices; accent hues form a
/// separate radio group whose default is the Direction-authored accent.
fn appearance_entries(s: &Studio) -> Vec<Entry> {
    use Entry::Separator as Sep;
    let mut list = Vec::new();
    for (key, direction) in [
        ("appearance-precision", Direction::Precision),
        ("appearance-instrument", Direction::Instrument),
        ("appearance-technical", Direction::Technical),
    ] {
        list.push(Entry::radio(
            key,
            direction.name(),
            "",
            s.direction() == direction,
        ));
    }
    list.push(Sep);
    list.push(Entry::radio(
        "accent-theme",
        "Theme default accent",
        "",
        s.layout.accent.is_none(),
    ));
    for accent in Accent::ALL {
        list.push(swatched(
            Entry::radio(
                accent_key(accent),
                accent.name(),
                "",
                s.layout.accent == Some(accent),
            ),
            accent.color(),
        ));
    }
    list
}

/// Every action a menu item can run. Item activation closes the menu first,
/// then performs the same operation the consolidated chrome buttons and
/// command palette entries already exposed — this is a reorganization of
/// existing functionality, not new behaviour.
fn execute(s: &mut Studio, tx: &mut Tx, key: &str) {
    // Enter, Space and mnemonics converge here. A held key can predate the
    // popup; ignore it before dismissing the menu or moving focus.
    if matches!(key, "menu-play-stop" | "menu-play-pause") && tx.key_repeat() {
        return;
    }
    // Appearance is a flyout parent, not an action: pressing it opens the
    // flyout in place instead of dismissing the menu it belongs to.
    if key == "appearance" {
        let ring = tx.focus_visible();
        open_appearance(s, tx, ring);
        return;
    }
    // Return to the trigger unless the action explicitly focuses an editor.
    if let Some(menu @ (Menu::Transport | Menu::AddTrack)) = s.menus.open {
        tx.return_focus(trigger_key(menu), tx.focus_visible());
    }
    if matches!(key, "menu-play-stop" | "menu-play-pause") && s.performance_take.recording() {
        let cutoff = s.menus.input_until;
        s.menus.close();
        tx.instant();
        crate::performance_take::finish_input_at(s, tx, cutoff);
        return;
    }
    release_input(s, tx);
    tx.instant();
    if let Some(index) = key
        .strip_prefix("open-recent-")
        .and_then(|n| n.parse::<usize>().ok())
    {
        if let Some(path) = s.layout.recents.entries.get(index).map(|e| e.path.clone()) {
            s.request(session::Transition::Open(path), tx);
        }
        return;
    }
    match key {
        "new-project" => session::save_dialog(s, tx, true),
        "open-project" => session::open(s, tx),
        "clear-recents" => {
            s.layout.recents.clear();
            s.layout.mark();
        }
        "menu-save" => s.save_current(tx),
        "save-as" => session::save_dialog(s, tx, false),
        "save-copy" => s.save(),
        "collect-save" => super::collect::start(s, tx),
        "collect-path" => super::collect::start_path(s, tx),
        "import" => session::import_dialog(s, tx),
        "menu-import-midi" => super::notes::import(s, tx),
        "export" => s.switch(Page::Output),
        "recover" => {
            if let Some(path) = s.recovery.candidate().map(|p| p.to_owned()) {
                s.request(session::Transition::Open(path), tx);
            }
        }
        "menu-quit" => s.request(session::Transition::Quit, tx),
        "edit-undo" => s.undo(),
        "edit-redo" => s.redo(),
        "menu-cut" => edit_action(s, "cut"),
        "menu-copy" => edit_action(s, "copy"),
        "menu-paste" => edit_action(s, "paste"),
        "menu-duplicate" => edit_action(s, "duplicate"),
        "menu-delete" => edit_action(s, "delete"),
        "menu-select-all" => edit_action(s, "select-all"),
        "menu-split" => edit_action(s, "split"),
        "menu-consolidate" => super::bounce::consolidate(s),
        "menu-add-audio" => commands::add_track(s, tx, Create::Audio),
        "menu-add-forge" => commands::add_track(s, tx, Create::Forge),
        "menu-add-drums" => commands::add_track(s, tx, Create::Drums),
        "menu-add-return" => commands::add_return(s, tx),
        #[cfg(feature = "manifold-experimental")]
        "menu-add-strings" => commands::add_track(s, tx, Create::Strings),
        #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
        "menu-strings" => commands::open_strings(s, tx),
        #[cfg(feature = "workspace-experimental")]
        "menu-grains" => commands::open_grains(s, tx),
        "menu-zoom-in" => {
            s.switch(Page::Arrange);
            s.zoom_at(true, None);
        }
        "menu-zoom-out" => {
            s.switch(Page::Arrange);
            s.zoom_at(false, None);
        }
        "menu-zoom-fit" => {
            s.switch(Page::Arrange);
            s.zoom = 1;
            s.left = 0.;
        }
        "menu-follow" => {
            s.follow = !s.follow;
            s.notice = if s.follow {
                "Playhead follow on"
            } else {
                "Playhead follow off"
            }
            .into();
        }
        "menu-overview" => super::settings::overview(s),
        "menu-bottom-panel" => super::bottom::toggle(s),
        "menu-inspector" => super::bottom::select_keep_editor(s),
        "menu-reduced-motion" => super::settings::motion(s),
        "appearance-precision" => s.set_style(session::style_for_direction(Direction::Precision)),
        "appearance-instrument" => s.set_style(session::style_for_direction(Direction::Instrument)),
        "appearance-technical" => s.set_style(session::style_for_direction(Direction::Technical)),
        "accent-theme" => s.set_accent(None),
        "menu-play-stop" => s.play_stop(),
        "menu-play-pause" => s.toggle(),
        "menu-return" => s.seek(0),
        "menu-loop" => s.apply_action("loop"),
        "menu-tempo-up" => s.apply_action("tempo-up"),
        "menu-tempo-down" => s.apply_action("tempo-down"),
        "menu-record" => s.switch(Page::Record),
        "menu-tour" => {
            s.tour = Some(crate::tour::State::new());
        }
        "menu-commands" => {
            // Give the dialog a surviving opener before it takes focus. A
            // return_focus request would record the disappearing row instead.
            tx.focus(trigger_key(Menu::Help), tx.focus_visible());
            super::commands::open(s);
        }
        "menu-help" => super::dock::help(s),
        "menu-styles" => super::dock::styles(s),
        "menu-link" => super::link::show(s),
        "menu-diagnostics" => super::dock::diagnostics(s),
        "menu-about" => s.switch(Page::Settings),
        page_key if accent_from_key(page_key).is_some() => {
            s.set_accent(accent_from_key(page_key));
        }
        page_key => {
            if let Some((_, page, _, _)) = pages(s).into_iter().find(|(k, _, _, _)| *k == page_key)
            {
                match page {
                    Page::Mixer => super::bottom::select(s, super::layout::BottomTab::Mixer),
                    Page::Devices => super::bottom::select(s, super::layout::BottomTab::Devices),
                    Page::Browser => s.toggle_browser(tx),
                    _ => super::commands::show(s, tx, page),
                }
            } else {
                let tool = match page_key {
                    "automation" => Some(Page::Automation),
                    "stretch" => Some(Page::Stretch),
                    "menu-bounce-page" => Some(Page::Bounce),
                    "comp" => Some(Page::Comp),
                    "menu-relink-page" => Some(Page::Relink),
                    "record" => Some(Page::Record),
                    "plugins" => Some(Page::Plugins),
                    "tracks" => Some(Page::Tracks),
                    "ideas" => Some(Page::Ideas),
                    "settings" => Some(Page::Settings),
                    _ => None,
                };
                if let Some(page) = tool {
                    s.switch(page);
                }
            }
        }
    }
}

/// Clip edits share the command palette's semantics: they act on the
/// arrangement selection, dropping into the Edit page when invoked elsewhere.
fn edit_action(s: &mut Studio, action: &'static str) {
    if !matches!(s.page, Page::Arrange | Page::Edit) {
        s.switch(Page::Edit);
    }
    s.apply_action(action);
}

fn item_index(entries: &[Entry], key: &str) -> Option<usize> {
    entries.iter().position(|e| match e {
        Entry::Item(item) => item.key == key,
        Entry::Separator => false,
    })
}

/// Vertical geometry of one entry in unscaled points: top edge and height.
fn entry_y(entries: &[Entry], index: usize) -> (f32, f32) {
    let mut y = PAD;
    for (i, entry) in entries.iter().enumerate() {
        let h = match entry {
            Entry::Item(_) => ROW,
            Entry::Separator => SEP,
        };
        if i == index {
            return (y, h);
        }
        y += h;
    }
    (y, 0.)
}

fn content_height(entries: &[Entry]) -> f32 {
    PAD + entries
        .iter()
        .map(|e| match e {
            Entry::Item(_) => ROW,
            Entry::Separator => SEP,
        })
        .sum::<f32>()
}

fn item_keys(entries: &[Entry]) -> Vec<&'static str> {
    entries
        .iter()
        .filter_map(|e| match e {
            Entry::Item(item) => Some(item.key),
            Entry::Separator => None,
        })
        .collect()
}

/// Menu-item access key. Where a first letter is unambiguous it is used;
/// crowded menus assign the conventional or next mnemonic explicitly. The
/// keys are interaction affordances only — semantic element keys and shortcut
/// chords are unchanged.
fn item_mnemonic(item: &Item) -> Option<char> {
    let explicit = match item.key {
        "new-project" => 'n',
        "open-project" => 'o',
        "menu-save" => 's',
        "save-as" => 'a',
        "save-copy" => 'c',
        "import" => 'i',
        "menu-import-midi" => 'm',
        "export" => 'e',
        "recover" => 'r',
        "menu-quit" => 'q',
        "edit-undo" => 'u',
        "edit-redo" => 'r',
        "menu-cut" => 'x',
        "menu-copy" => 'c',
        "menu-paste" => 'v',
        "menu-duplicate" => 'd',
        "menu-delete" => 'l',
        "menu-select-all" => 'a',
        "menu-split" => 's',
        "menu-consolidate" => 'j',
        "menu-add-audio" => 'i',
        "menu-add-forge" => 'f',
        "menu-add-drums" => 'k',
        "menu-add-return" => 'b',
        "menu-add-strings" => 'p',
        "menu-strings" => 'w',
        "menu-grains" => 'l',
        "arrange" => 'a',
        "mixer" => 'm',
        "devices" => 'd',
        "edit" => 'e',
        "notes" => 'n',
        "drums" => 'r',
        "browser" => 'b',
        "routing" => 'g',
        "sampler" => 's',
        "menu-zoom-in" => 'z',
        "menu-zoom-out" => 'u',
        "menu-zoom-fit" => 't',
        "menu-follow" => 'f',
        "menu-overview" => 'o',
        "menu-bottom-panel" => 'b',
        "menu-inspector" => 'i',
        "menu-reduced-motion" => 'r',
        "appearance" => 'p',
        "menu-play-stop" => 'p',
        "menu-play-pause" => 'a',
        "menu-return" => 'r',
        "menu-loop" => 'l',
        "menu-tempo-up" => 'u',
        "menu-tempo-down" => 'd',
        "menu-record" => 'c',
        "menu-commands" => 'c',
        "menu-help" => 'k',
        "menu-styles" => 's',
        "menu-link" => 'l',
        "menu-diagnostics" => 'd',
        "menu-about" => 'a',
        "accent-theme" => 'd',
        _ => '\0',
    };
    if explicit != '\0' {
        return Some(explicit);
    }
    item.label
        .chars()
        .find(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
}

fn activate_mnemonic(s: &mut Studio, tx: &mut Tx, menu: Menu, letter: char) -> bool {
    let list = if s.menus.appearance {
        appearance_entries(s)
    } else {
        entries(s, menu)
    };
    for entry in &list {
        let Entry::Item(item) = entry else { continue };
        if item_mnemonic(item) == Some(letter) {
            if item.enabled {
                execute(s, tx, item.key);
            }
            return true;
        }
    }
    false
}

/// Move keyboard focus to the item at `target` in items-only order, then
/// scroll the focused row into view. Disabled items stay focusable per the
/// ARIA menu pattern: they are discoverable, read as unavailable, and simply
/// do not activate.
fn focus_item(s: &mut Studio, tx: &mut Tx, menu: Menu, target: usize) {
    let list = entries(s, menu);
    let keys = item_keys(&list);
    if keys.is_empty() {
        return;
    }
    let next = target.min(keys.len() - 1);
    s.menus.trigger_focus = false;
    s.menus.hot = next;
    let key = keys[next];
    tx.focus(key, true);
    if let Some(index) = item_index(&list, key) {
        let (top, h) = entry_y(&list, index);
        let view = s.menus.viewport.get();
        let scroll = s.menus.scroll;
        if top < scroll + PAD {
            s.menus.scroll = (top - PAD).max(0.);
        } else if top + h > scroll + view {
            s.menus.scroll = top + h - view;
        }
    }
    tx.instant();
}

/// Activate the roving item, as Enter or Space would on a focused menu item.
fn activate_hot(s: &mut Studio, tx: &mut Tx, menu: Menu) {
    let list = entries(s, menu);
    let keys = item_keys(&list);
    if let Some(key) = keys.get(s.menus.hot).copied() {
        let enabled = list.iter().any(|e| match e {
            Entry::Item(item) => item.key == key && item.enabled,
            Entry::Separator => false,
        });
        if enabled {
            execute(s, tx, key);
        }
    }
}

fn current_hot_key(s: &Studio, menu: Menu) -> Option<&'static str> {
    item_keys(&entries(s, menu)).get(s.menus.hot).copied()
}

/// Open View's Appearance flyout. Keyboard invocation focuses the current
/// theme row; pointer hover merely opens the flyout while the parent row
/// remains the hovered/focused control.
fn open_appearance(s: &mut Studio, tx: &mut Tx, ring: bool) {
    if s.menus.open != Some(Menu::View) {
        return;
    }
    s.menus.appearance = true;
    s.menus.appearance_hot = match s.direction() {
        Direction::Precision => 0,
        Direction::Instrument => 1,
        Direction::Technical => 2,
    };
    if ring {
        let keys = item_keys(&appearance_entries(s));
        if let Some(key) = keys.get(s.menus.appearance_hot) {
            tx.focus(*key, true);
        }
    }
    tx.instant();
}

fn focus_appearance_item(s: &mut Studio, tx: &mut Tx, target: usize, ring: bool) {
    let keys = item_keys(&appearance_entries(s));
    if keys.is_empty() {
        return;
    }
    let next = target.min(keys.len() - 1);
    s.menus.appearance_hot = next;
    tx.focus(keys[next], ring);
    tx.instant();
}

fn step_appearance_focus(s: &mut Studio, tx: &mut Tx, step: isize) {
    let count = item_keys(&appearance_entries(s)).len();
    if count == 0 {
        return;
    }
    let n = count as isize;
    let hot = s.menus.appearance_hot.min(count - 1) as isize;
    let next = (hot + step).rem_euclid(n) as usize;
    focus_appearance_item(s, tx, next, true);
}

fn activate_appearance_hot(s: &mut Studio, tx: &mut Tx) {
    let keys = item_keys(&appearance_entries(s));
    if let Some(key) = keys.get(s.menus.appearance_hot).copied() {
        execute(s, tx, key);
    }
}

fn activate_current(s: &mut Studio, tx: &mut Tx, menu: Menu) {
    if s.menus.appearance {
        activate_appearance_hot(s, tx);
    } else if menu == Menu::View && current_hot_key(s, menu) == Some("appearance") {
        open_appearance(s, tx, true);
    } else {
        activate_hot(s, tx, menu);
    }
}

/// Left from an open flyout returns keyboard focus to its parent row, as in
/// Windows and macOS submenu navigation.
fn close_appearance_to_parent(s: &mut Studio, tx: &mut Tx) {
    s.menus.appearance = false;
    let keys = item_keys(&entries(s, Menu::View));
    if let Some(index) = keys.iter().position(|key| *key == "appearance") {
        focus_item(s, tx, Menu::View, index);
    } else {
        tx.instant();
    }
}

/// Arrow stepping wraps; Home/End and the page keys clamp through the wrap.
fn step_focus(s: &mut Studio, tx: &mut Tx, menu: Menu, step: isize) {
    let count = item_keys(&entries(s, menu)).len();
    if count == 0 {
        return;
    }
    let n = count as isize;
    let hot = s.menus.hot.min(count - 1) as isize;
    let next = (hot + step).rem_euclid(n) as usize;
    focus_item(s, tx, menu, next);
}

/// Shortcut-hint geometry shared by the menu bar and the context menu: the
/// column's left edge in unscaled points and the label's character budget.
/// The hint strings are static and short, so a worst-case per-character
/// estimate reserves slightly more room than the glyphs need — the error
/// direction widens the gap rather than closing it.
pub(crate) fn hint_layout(width: f32, shortcut: &str) -> (f32, usize) {
    let sc_x = if shortcut.is_empty() {
        width - 12.
    } else {
        width - 12. - (shortcut.chars().count() as f32 * 8. + 12.)
    };
    let max_chars = ((sc_x - 22. - 12.) / 7.).max(6.) as usize;
    (sc_x, max_chars)
}

/// Render one menu row. The same row contract is shared by top-level menus
/// and the Appearance flyout; `in_appearance` only changes which roving
/// highlight the row reports to and how hover opens/closes the flyout.
fn item_row(
    p: &Palette,
    width: f32,
    menu: Menu,
    item: &Item,
    y: f32,
    in_appearance: bool,
    autofocus: bool,
) -> El {
    let u = p.scale;
    let key = item.key;
    let shortcut = super::commands::shortcut(item.shortcut);
    let (role, checked) = match item.role {
        Role::Action => ("menuitem", None),
        Role::Check(on) => ("menuitemcheckbox", Some(on)),
        Role::Radio(on) => ("menuitemradio", Some(on)),
    };
    let mut row = el()
        .key(key)
        .role(role)
        .label(if shortcut.is_empty() {
            item.label.clone()
        } else {
            format!("{} {shortcut}", item.label)
        })
        .size((width - 12.) * u, (ROW - 4.) * u)
        .radius(4. * u)
        .focusable(true)
        .aria_disabled(!item.enabled)
        .hover_fill(if item.enabled {
            p.accent.alpha(0.16)
        } else {
            p.panel
        })
        .focus_fill(if item.enabled {
            p.accent.alpha(0.22)
        } else {
            p.grid.alpha(0.35)
        })
        .on_focus_change(move |s: &mut Studio, focused, _| {
            if focused {
                let keys = if in_appearance {
                    item_keys(&appearance_entries(s))
                } else {
                    item_keys(&entries(s, menu))
                };
                if let Some(pos) = keys.iter().position(|k| *k == key) {
                    if in_appearance {
                        s.menus.appearance_hot = pos;
                    } else {
                        s.menus.hot = pos;
                    }
                }
            }
        })
        .on_hover_change(move |s: &mut Studio, hovering, tx| {
            if hovering {
                if in_appearance {
                    let keys = item_keys(&appearance_entries(s));
                    if let Some(pos) = keys.iter().position(|k| *k == key) {
                        s.menus.appearance_hot = pos;
                    }
                } else {
                    s.menus.trigger_focus = false;
                    if key == "appearance" {
                        open_appearance(s, tx, false);
                    } else if s.menus.appearance {
                        s.menus.appearance = false;
                        tx.instant();
                    }
                }
                tx.focus(key, false);
            }
        })
        .on_mount(move |s: &mut Studio, tx| {
            if autofocus && !s.menus.trigger_focus {
                tx.focus(key, false);
            }
        });
    if key == "menu-quit" {
        row = row.help("Quit RizzDAW. If the project has unsaved changes, choose whether to save before quitting.");
    }
    if let Some(on) = checked {
        row = row.checked(on);
    }
    if item.enabled {
        row = row.on_press(move |s: &mut Studio, tx: &mut Tx| {
            if s.menus.open == Some(menu) {
                execute(s, tx, key);
            }
        });
    }
    let ink = if item.enabled { p.ink } else { p.dim };
    // Checkzone: checkboxes and radios draw a tick when on; the column stays
    // reserved so labels align across the whole menu.
    let mut children = el().size((width - 12.) * u, (ROW - 4.) * u);
    if checked == Some(true) {
        children = children.child(p.label("✓", 12., 700., p.accent).absolute(6. * u, 4. * u));
    }
    // Shortcut hints right-align against the trailing inset instead of
    // floating at a fixed left offset: the hint strings are static and short,
    // so a worst-case per-character estimate reserves slightly more room than
    // the glyphs need — the error direction widens the gap rather than
    // closing it. The label elides ahead of the column rather than running
    // underneath it ("Developer diagnostics" + F12 collided at every scale,
    // reported at 125%); the accessibility label keeps the full text.
    let (sc_x, max_chars) = hint_layout(width, &shortcut);
    children = children.child(
        p.label(crate::art::short(&item.label, max_chars), 12.5, 550., ink)
            .absolute(22. * u, 5. * u),
    );
    if !shortcut.is_empty() {
        children = children.child(
            p.label(shortcut, 10.5, 550., p.dim)
                .absolute(sc_x * u, 7. * u),
        );
    }
    if let Some(swatch) = item.swatch {
        children = children.child(
            el().size(11. * u, 11. * u)
                .radius(5.5 * u)
                .fill(swatch)
                .border(1., p.panel)
                .absolute((width - 40.) * u, 6. * u),
        );
    }
    row.child(children.absolute(0., 0.)).absolute(6. * u, y)
}

/// The menu bar row: triggers on the left, quick-edit and the command palette
/// entry on the right. Height [`BAR_H`].
pub fn bar(s: &Studio, p: &Palette, w: f32) -> El {
    let u = p.scale;
    let mut row = el()
        .key("menu-bar")
        .role("menubar")
        .label("Application menus")
        .size(w, BAR_H * u)
        .fill(p.panel)
        .border_sides([0., 0., 1., 0.], p.grid);
    let triggers = trigger_rects(u, s.ui_zoom);
    for ((menu, name), (_, rect)) in MENUS.into_iter().zip(triggers) {
        let shown = s.menus.open == Some(menu);
        let key = trigger_key(menu);
        let mut trigger = el()
            .key(key.clone())
            .role("menuitem")
            .label(format!("{name} menu"))
            .focusable(!crate::timeline_tools::dock_focus(s) || MENUS[s.menus.bar_hot].0 == menu)
            .on_key_preview(move |s: &mut Studio, event, tx| {
                if !crate::timeline_tools::dock_focus(s)
                    || s.menus.input_cutoff().is_some()
                    || event.mods != rune::Mods::NONE
                {
                    return false;
                }
                let step = match event.key {
                    Key::Left => MENUS.len() - 1,
                    Key::Right => 1,
                    _ => return false,
                };
                s.menus.bar_hot = (s.menus.bar_hot + step) % MENUS.len();
                tx.focus_when_shown(trigger_key(MENUS[s.menus.bar_hot].0), true);
                tx.instant();
                true
            })
            .expanded(shown)
            .has_popup(HasPopup::Menu)
            .size((rect[2] - rect[0]).max(1.), 24. * u)
            .center()
            .radius(4. * u)
            .fill(if shown { p.accent } else { p.panel })
            .hover_fill(if shown {
                p.accent
            } else {
                p.grid.mix(p.ink, 0.12)
            })
            .focus_ring(2., 1., p.accent)
            .press_on_return()
            .on_press(move |s: &mut Studio, tx: &mut Tx| toggle(s, tx, menu))
            .on_hover_change(move |s: &mut Studio, hovering, tx| {
                // Menubar light-switch: while a menu is open, hovering a
                // sibling trigger adopts it, as desktop menu bars do. The
                // overlay's scrim passes hover through, so this fires.
                if hovering && s.menus.open.is_some() && s.menus.open != Some(menu) {
                    open(s, menu);
                    tx.instant();
                }
            })
            .child(p.label(name, 12.5, 650., if shown { p.bg } else { p.ink }));
        // All menus reuse one popup key. Only its current trigger owns it.
        if shown {
            trigger = trigger.controls("menu-popup");
        }
        let access = &name[..1];
        let trigger = tooltip_keys(trigger, format!("Open the {name} menu"), ["Alt", access]);
        row = row.child(trigger.absolute(rect[0], 4. * u));
    }
    // Right cluster: undo/redo quick access, dirty state, palette entry.
    let mut right = w - 10. * u;
    let primary = super::commands::PRIMARY;
    // The additional inset must not push Undo or the edited marker over Help.
    let compact = cfg!(target_os = "macos") && right - triggers[4].1[2] < 330. * u;
    let (commands_w, label) = if compact {
        (60., "Cmd+K")
    } else {
        (132., "Commands   Ctrl+K")
    };
    right -= commands_w * u;
    row = row.child(
        tooltip_keys(
            p.control(
                "commands",
                &super::commands::shortcut(label),
                commands_w,
                false,
                super::commands::open,
            )
            .press_on_return(),
            "Open the command palette",
            [primary, "K"],
        )
        .absolute(right, 2. * u),
    );
    // Placed right to left: Redo outermost, Undo to its left, so the pair
    // reads Undo then Redo in the conventional order.
    for (name, undo, enabled) in [
        ("Redo", false, s.song.ctl.undo_stack().can_redo()),
        ("Undo", true, s.song.ctl.undo_stack().can_undo()),
    ] {
        right -= 64. * u;
        let button = if enabled && !s.performance_take.active() {
            p.control(name, name, 58., false, move |s| {
                if undo { s.undo() } else { s.redo() }
            })
        } else {
            el().key(name)
                .size(58. * u, 28. * u)
                .center()
                .aria_disabled(true)
                .label(if s.performance_take.active() {
                    format!("{name} unavailable · Keep or discard the MIDI take first")
                } else {
                    format!("{name} (nothing to {})", if undo { "undo" } else { "redo" })
                })
                .child(p.label(name, 12., 500., p.dim))
        };
        let button = tooltip_keys(
            button,
            if s.performance_take.active() {
                "Keep or discard the MIDI take first"
            } else if undo {
                "Undo the last edit"
            } else {
                "Redo the last undone edit"
            },
            [primary, if undo { "Z" } else { "Y" }],
        );
        row = row.child(button.absolute(right, 2. * u));
    }
    if s.saving.is_some()
        || s.song.ctl.undo_stack().is_dirty()
        || s.song.ctl.plugin_changes_pending()
    {
        right -= 62. * u;
        row = row.child(
            p.label(
                if s.saving.is_some() {
                    "Saving…"
                } else {
                    "Edited  ●"
                },
                11.,
                650.,
                p.accent,
            )
            .key("dirty-indicator")
            .absolute(right, 9. * u),
        );
    }
    row
}

/// Dismiss the open menu, returning focus to its trigger with `tx` when the
/// dismissal came from the keyboard.
pub fn dismiss(s: &mut Studio, tx: &mut Tx, ring: bool) {
    if let Some(menu) = s.menus.open {
        release_input(s, tx);
        tx.return_focus(trigger_key(menu), ring);
        tx.instant();
    }
}

/// The open menu's overlay layer: a window-sized press scrim below the
/// dropdown plus the anchored dropdown itself. Mounted at the root so it
/// escapes the chrome's clipping.
///
/// The scrim follows the non-modal menubar pattern (as native Win32/GTK
/// menu bars and rune-kit's `Menubar`): hover passes through it, so trigger
/// hover-switching keeps working, and presses on it are swallowed — except a
/// press landing on a menu trigger, which the scrim forwards as a switch (or
/// a close on the open menu's own trigger), hit-tested against the bar's
/// known trigger geometry. Escape light-dismisses wherever focus sits.
pub fn overlay(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let Some(menu) = s.menus.open else {
        return el();
    };
    let u = p.scale;
    let name = menu_name(menu);
    let trigger = trigger_key(menu);
    let list = entries(s, menu);
    let content = content_height(&list) * u;
    let avail = (h - (BAR_H + 16.) * u).max(120. * u);
    let height = content.min(avail);
    s.menus.viewport.set(height / u);
    let max_scroll = (content - height).max(0.) / u;
    let scroll = s.menus.scroll.clamp(0., max_scroll);
    let triggers = trigger_rects(u, s.ui_zoom);

    let scrim = el()
        .key("menu-scrim")
        .role("none")
        .absolute(0., 0.)
        .size(w, h)
        .hover_passes_below()
        .press_on_down()
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            // The popup wins hits inside its own bounds. An exposed Stop
            // button, however, must not cost a separate dismissal click.
            let [left, top, right, bottom] = super::art::stop_bounds(w, u);
            if tx.press_point().is_some_and(|p| {
                (left..right).contains(&p.window_x) && (top..bottom).contains(&p.window_y)
            }) {
                // Dismissal restores UI eligibility, not ownership of any
                // MIDI received while the menu was handling input.
                let cutoff = s.menus.input_until;
                // Stop owns the one and only snapshot on this path.
                s.menus.close();
                if !s.performance_take.recording() {
                    crate::performance_take::resume_after_menu(s, tx, cutoff);
                }
                tx.return_focus(trigger_key(menu), false);
                tx.instant();
                s.stop_from_ui(tx, cutoff);
                return;
            }
            let hit = tx.press_point().and_then(|point| {
                triggers.into_iter().find_map(|(m, rect)| {
                    (point.window_x >= rect[0]
                        && point.window_x < rect[2]
                        && point.window_y >= rect[1]
                        && point.window_y < rect[3])
                        .then_some(m)
                })
            });
            match hit {
                // Pressing the open menu's own trigger toggles it closed.
                Some(m) if m == menu => dismiss(s, tx, false),
                // Pressing a sibling trigger adopts its menu in one press.
                Some(m) => {
                    open(s, m);
                    tx.instant();
                }
                // Anything else is swallowed: the menu closes and the
                // arrangement below never sees the press.
                None => dismiss(s, tx, false),
            }
        })
        .on_wheel(|s: &mut Studio, _, tx| {
            dismiss(s, tx, false);
            true
        });

    let mut popup = el()
        .key("menu-popup")
        .role("menu")
        .label(format!("{name} menu"))
        .on_press(|_: &mut Studio, _: &mut Tx| {})
        .on_escape(|s: &mut Studio, tx| dismiss(s, tx, true))
        .size(WIDTH * u, height)
        .fill(p.panel)
        .radius(7. * u)
        .border(1., p.grid)
        .clip_rounded(7. * u)
        .shadow(8., 24., p.bg.alpha(0.5))
        .anchored_fit(trigger, Side::Bottom, Align::Start, 3. * u)
        .anchored_margin(6. * u)
        .transition(
            Transition::scale_anchor(0.97, rune::Vec2::new(0.15, 0.0))
                .combined(Transition::opacity()),
        )
        .transition_motion(
            rune::Curve::tween(0.11, rune::Easing::EASE_OUT),
            rune::Curve::tween(0.07, rune::Easing::EASE_IN),
        )
        .on_wheel(move |s: &mut Studio, ev, tx| {
            if ev.cancelled {
                return true;
            }
            let step = ev.ticks.map_or(ev.dy / u, |t| t * ROW);
            let list = entries(s, menu);
            let max = (content_height(&list) - s.menus.viewport.get()).max(0.);
            let next = (s.menus.scroll - step).clamp(0., max);
            if next != s.menus.scroll {
                s.menus.scroll = next;
                tx.instant();
            }
            true
        })
        .key_layer(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.alt {
                return false;
            }
            match ev.key {
                // Activation resolves through the roving position rather than
                // focus activation semantics (AppKit sends Return to the
                // default button); disabled items simply do not activate.
                Key::Enter => activate_current(s, tx, menu),
                Key::Text(ref k) if k == " " => activate_current(s, tx, menu),
                Key::Down => {
                    if s.menus.appearance {
                        step_appearance_focus(s, tx, 1);
                    } else if s.menus.trigger_focus {
                        // Alt+T focuses the trigger, not the first command.
                        focus_item(s, tx, menu, 0);
                    } else {
                        step_focus(s, tx, menu, 1);
                    }
                }
                Key::Up => {
                    if s.menus.appearance {
                        step_appearance_focus(s, tx, -1);
                    } else {
                        step_focus(s, tx, menu, -1);
                    }
                }
                Key::Home => {
                    if s.menus.appearance {
                        focus_appearance_item(s, tx, 0, true);
                    } else {
                        focus_item(s, tx, menu, 0);
                    }
                }
                Key::End => {
                    if s.menus.appearance {
                        focus_appearance_item(s, tx, usize::MAX, true);
                    } else {
                        focus_item(s, tx, menu, usize::MAX);
                    }
                }
                Key::PageDown => {
                    if s.menus.appearance {
                        step_appearance_focus(s, tx, 8);
                    } else {
                        step_focus(s, tx, menu, 8);
                    }
                }
                Key::PageUp => {
                    if s.menus.appearance {
                        step_appearance_focus(s, tx, -8);
                    } else {
                        step_focus(s, tx, menu, -8);
                    }
                }
                Key::Right => {
                    if s.menus.appearance {
                        // Already at the deepest level: Right has no target in
                        // the flyout, matching native submenu behavior.
                    } else if menu == Menu::View && current_hot_key(s, menu) == Some("appearance") {
                        open_appearance(s, tx, true);
                    } else {
                        bar_walk(s, tx, menu, 1);
                    }
                }
                Key::Left => {
                    if s.menus.appearance {
                        close_appearance_to_parent(s, tx);
                    } else {
                        bar_walk(s, tx, menu, -1);
                    }
                }
                Key::Text(_) => {
                    if let Some(letter) = text_letter(ev) {
                        activate_mnemonic(s, tx, menu, letter);
                    }
                }
                _ => return false,
            }
            true
        });

    for (index, entry) in list.iter().enumerate() {
        let Entry::Item(item) = entry else {
            let (top, _) = entry_y(&list, index);
            popup = popup.child(
                el().size((WIDTH - 20.) * u, 1.)
                    .absolute(10. * u, (top + SEP / 2. - scroll) * u)
                    .fill(p.grid),
            );
            continue;
        };
        let (top, _) = entry_y(&list, index);
        let y = (top - scroll) * u;
        if y + ROW * u < 0. || y > height {
            continue;
        }
        popup = popup.child(item_row(p, WIDTH, menu, item, y, false, index == 0));
    }

    let mut layer = el()
        .key("menu-layer")
        .absolute(0., 0.)
        .size(w, h)
        .child(scrim)
        .child(popup);

    if menu == Menu::View && s.menus.appearance {
        let sublist = appearance_entries(s);
        let subheight = content_height(&sublist) * u;
        let mut subpopup = el()
            .key("appearance-popup")
            .role("menu")
            .label("Appearance")
            .on_press(|_: &mut Studio, _: &mut Tx| {})
            .on_escape(|s: &mut Studio, tx| dismiss(s, tx, true))
            .on_wheel(|_: &mut Studio, _, _| true)
            .size(APPEARANCE_WIDTH * u, subheight)
            .fill(p.panel)
            .radius(7. * u)
            .border(1., p.grid)
            .clip_rounded(7. * u)
            .shadow(8., 24., p.bg.alpha(0.5))
            .anchored_fit("appearance", Side::Right, Align::Start, 2. * u)
            .anchored_margin(6. * u)
            .transition(
                Transition::scale_anchor(0.97, rune::Vec2::new(0.0, 0.15))
                    .combined(Transition::opacity()),
            )
            .transition_motion(
                rune::Curve::tween(0.1, rune::Easing::EASE_OUT),
                rune::Curve::tween(0.06, rune::Easing::EASE_IN),
            );
        for (index, entry) in sublist.iter().enumerate() {
            let Entry::Item(item) = entry else {
                let (top, _) = entry_y(&sublist, index);
                subpopup = subpopup.child(
                    el().size((APPEARANCE_WIDTH - 20.) * u, 1.)
                        .absolute(10. * u, (top + SEP / 2.) * u)
                        .fill(p.grid),
                );
                continue;
            };
            let (top, _) = entry_y(&sublist, index);
            subpopup = subpopup.child(item_row(
                p,
                APPEARANCE_WIDTH,
                menu,
                item,
                top * u,
                true,
                false,
            ));
        }
        layer = layer.child(subpopup);
    }
    layer
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::accesskit::{Node, NodeId, Role as AkRole, Toggled, TreeUpdate};
    use rune::{Env, KeyEvent, Modifier, Mods, Runtime};

    fn runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        runtime_for(&path)
    }

    fn runtime_for(path: &std::path::Path) -> anyhow::Result<Runtime<Studio>> {
        let mut rt = Runtime::new(
            Studio::new(crate::Score::load(path, true)?),
            crate::view,
            (1280., 720.),
            Env::new(true, 1.),
        );
        rt.set_modifier_keys(true);
        rt.on_key = Some(crate::studio_key);
        Ok(rt)
    }

    fn key(rt: &mut Runtime<Studio>, k: Key) {
        let event = KeyEvent::from(k);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn chord(rt: &mut Runtime<Studio>, text: &str, mods: Mods) {
        let event = KeyEvent {
            key: Key::Text(text.into()),
            mods,
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn alt(rt: &mut Runtime<Studio>, pressed: bool) {
        rt.key(KeyEvent {
            key: Key::Modifier {
                modifier: Modifier::AltLeft,
                pressed,
            },
            mods: if pressed { Mods::ALT } else { Mods::NONE },
        });
        rt.frame(0.016);
    }

    fn focused(rt: &Runtime<Studio>, key: &str) -> (bool, bool) {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| (e.focused, e.focus_visible))
            .unwrap_or((false, false))
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn zoomed_titlebar_keeps_clearance_and_scrim_switches_menus() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        for zoom in [0.5, 1., 2.] {
            rt.state.ui_zoom = zoom;
            rt.frame(0.016);
            assert!(trigger_rects(1., zoom)[0].1[0] * zoom >= 76. - 0.01);
            rt.click("menu-file");
            assert_eq!(rt.state.menus.open, Some(Menu::File));
            rt.click("menu-edit");
            assert_eq!(rt.state.menus.open, Some(Menu::Edit));
            key(&mut rt, Key::Escape);
        }
        Ok(())
    }

    #[test]
    fn menu_opens_executes_and_light_dismisses() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        assert!(rt.find("menu-popup").is_none());
        rt.click("menu-file");
        assert!(rt.find("menu-popup").is_some());
        // Open the View menu and activate a page: navigation happens, menu closes.
        rt.click("menu-view");
        assert!(rt.find("menu-popup").is_some());
        rt.click("notes");
        rt.frame(0.016);
        assert!(rt.state.page == Page::Notes);
        assert!(!rt.state.menus.is_open());
        // Disabled undo cannot activate but stays discoverable.
        rt.click("menu-edit");
        assert!(rt.find("edit-undo").is_some());
        let doc = rt.state.song.doc().clone();
        rt.click("edit-undo");
        rt.frame(0.016);
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        // Escape dismisses without activating anything.
        assert!(
            rt.state.menus.is_open(),
            "disabled item keeps the menu open"
        );
        key(&mut rt, Key::Escape);
        rt.frame(0.016);
        assert!(!rt.state.menus.is_open());
        Ok(())
    }

    #[test]
    fn add_track_escape_tab_leaves_the_button_without_toggling_the_editor() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Tab.rizz"))?;
        for page in [Page::Arrange, Page::Edit] {
            let mut rt = runtime_for(&path)?;
            rt.state.switch(page);
            rt.state.layout.bottom_open = false;
            rt.frame(0.);
            rt.click("arrange-add-track");
            key(&mut rt, Key::Escape);
            assert_eq!(rt.presented_focus_key(), Some("arrange-add-track"));
            key(&mut rt, Key::Tab);
            assert!(rt.state.page == page);
            assert!(!rt.state.layout.bottom_open);
            assert!(!rt.state.menus.is_open());
            assert!(
                rt.presented_focus_key()
                    .is_some_and(|id| id != "arrange-add-track")
            );
        }
        Ok(())
    }

    #[test]
    fn add_track_escape_arrows_never_navigate_or_edit_the_timeline() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Arrows.rizz"))?;
        for page in [Page::Arrange, Page::Edit] {
            let mut rt = runtime_for(&path)?;
            // Up and Right have real destinations, including room for a nudge.
            rt.state.run(|ctl| {
                let track = ctl.add_track("Keys")?;
                ctl.append_midi(track)?;
                ctl.append_midi(track)?;
                Ok(())
            });
            rt.state.switch(page);
            let lane = rt.state.song.doc().tracks().len() - 1;
            rt.state.select_clip(lane, 0);
            rt.frame(0.);
            let doc = rt.state.song.doc().clone();
            let clip = rt.state.selected().unwrap().id();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let position = rt.state.position;
            for arrow in [Key::Right, Key::Left, Key::Up, Key::Down] {
                rt.click("arrange-add-track");
                key(&mut rt, Key::Escape);
                assert_eq!(rt.presented_focus_key(), Some("arrange-add-track"));
                let opens = arrow == Key::Down;
                key(&mut rt, arrow);
                assert_eq!(rt.state.menus.is_open(), opens);
                assert_eq!((rt.state.track, rt.state.clip), (lane, 0));
                assert_eq!(rt.state.selected().unwrap().id(), clip);
                assert_eq!(rt.state.position, position);
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
                assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
            }
        }
        Ok(())
    }

    #[test]
    fn arrange_add_track_cancels_then_adds_audio_and_a_real_return() -> anyhow::Result<()> {
        use rizz_engine::mix::v2;
        use std::sync::Arc;
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Add.rizz"))?;
        let mut rt = runtime_for(&path)?;
        rt.state.switch(Page::Arrange);
        rt.frame(0.);
        let blank = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("arrange-add-track");
        rt.frame(0.016);
        let tree = rt.accessibility_tree();
        let (_, trigger) = accessible(&tree, "arrange-add-track");
        assert_eq!(trigger.role(), AkRole::Button);
        assert_eq!(trigger.is_expanded(), Some(true));
        assert_eq!(trigger.controls(), &[accessible(&tree, "menu-popup").0]);
        key(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("arrange-add-track"));
        assert!(Arc::ptr_eq(&blank, rt.state.song.doc()));

        key(&mut rt, Key::Enter);
        key(&mut rt, Key::Home);
        key(&mut rt, Key::Enter);
        let audio = rt.state.song.doc().clone();
        let lane = &audio.tracks()[rt.state.track];
        assert!(blank.track(lane.id()).is_none());
        assert!(lane.clips().is_empty() && lane.native_instrument().is_none());
        assert_eq!(audio.tracks().len(), blank.tracks().len() + 1);
        rt.click("arrange-add-track");
        rt.click("menu-add-return");
        let bus = &rt.state.song.doc().tracks()[rt.state.track];
        assert!(audio.track(bus.id()).is_none());
        assert_eq!(v2::Patch::read(bus).unwrap().role, v2::Role::Return);
        assert!(bus.devices().is_empty());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        rt.click("menu-edit");
        rt.click("edit-undo");
        assert!(Arc::ptr_eq(&audio, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn edit_menu_starts_an_editable_instrument_from_blank_in_one_step() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Blank.rizz"))?;
        let mut rt = runtime_for(&path)?;
        rt.frame(0.);
        let blank = rt.state.song.doc().clone();
        chord(&mut rt, "e", Mods::ALT);
        assert!(rt.find("menu-add-forge").is_some());
        key(&mut rt, Key::Text("f".into()));
        assert!(!rt.state.menus.is_open());
        assert!(rt.state.page == Page::Notes, "{}", rt.state.notice);
        let track = &rt.state.song.doc().tracks()[rt.state.track];
        assert!(blank.track(track.id()).is_none());
        assert!(track.native_instrument().is_some_and(|slot| slot.enabled));
        let grid = crate::Controller::midi_grid(&track.clips()[rt.state.clip])?;
        assert_eq!(grid.bars, 4);
        assert!(grid.notes.is_empty());
        rt.click("menu-edit");
        rt.click("edit-undo");
        assert_eq!(rt.state.song.doc(), &blank);
        Ok(())
    }

    #[test]
    fn keyboard_walks_items_wraps_and_runs_enter() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        rt.click("menu-view");
        for _ in 0..4 {
            key(&mut rt, Key::Down);
        }
        key(&mut rt, Key::Enter);
        rt.frame(0.016);
        assert!(rt.state.page == Page::Notes, "{}", rt.state.notice);
        assert!(!rt.state.menus.is_open());
        // Right/Left walk the bar itself.
        rt.click("menu-file");
        key(&mut rt, Key::Right);
        assert!(rt.find("edit-undo").is_some(), "right adopts the Edit menu");
        key(&mut rt, Key::Left);
        assert!(rt.find("new-project").is_some(), "left returns to File");
        // In the View menu, Up from the first item (Arrange) wraps to the
        // last (Appearance). Enter opens its flyout with focus on the current
        // theme; Down then Enter chooses Modern Instrument.
        rt.click("menu-view");
        assert!(matches!(rt.state.style, super::super::Style::Precision));
        for _ in 0..9 {
            key(&mut rt, Key::Down);
        }
        key(&mut rt, Key::Enter);
        assert!(rt.find("appearance-popup").is_some());
        assert_eq!(rt.presented_focus_key(), Some("appearance-precision"));
        key(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("appearance-instrument"));
        key(&mut rt, Key::Enter);
        rt.frame(0.016);
        assert!(matches!(rt.state.style, super::super::Style::Instrument));
        assert!(!rt.state.menus.is_open());
        assert_eq!(rt.state.layout.theme, Direction::Instrument);
        Ok(())
    }

    #[test]
    fn appearance_flyout_selects_accent_and_marks_preferences_dirty() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        rt.click("menu-view");
        rt.click("appearance");
        rt.frame(0.016);
        assert!(rt.find("appearance-popup").is_some());
        assert!(rt.find("accent-violet").is_some());
        rt.click("accent-violet");
        rt.frame(0.016);
        assert_eq!(rt.state.layout.accent, Some(Accent::Violet));
        assert!(
            rt.state.layout.dirty,
            "accent choice is queued for persistence"
        );
        assert!(!rt.state.menus.is_open());
        // Reopening shows the choice as the checked radio row, with a swatch
        // element in the row for hue-first scanning.
        rt.click("menu-view");
        rt.click("appearance");
        rt.frame(0.016);
        let row = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("accent-violet"))
            .expect("violet accent row");
        assert_eq!(row.role, "menuitemradio");
        Ok(())
    }

    #[test]
    fn palette_cancel_prefers_the_opener_then_the_commands_button() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        for opener in [Some("tempo"), Some("menu-edit"), None] {
            rt.update(|_, tx| match opener {
                Some(key) => tx.focus(key, true),
                None => tx.blur(),
            });
            rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), opener);
            key(&mut rt, Key::Command('k'));
            assert_eq!(rt.presented_focus_key(), Some("command-search"));
            key(&mut rt, Key::Escape);
            assert_eq!(rt.presented_focus_key(), opener.or(Some("commands")));
        }
        key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("command-search"));
        Ok(())
    }

    #[test]
    fn palette_cancel_returns_to_help_after_its_command_row_unmounts() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        chord(&mut rt, "h", Mods::ALT);
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("menu-commands"));
        key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("command-search"));
        rt.ime(rune::Ime::Preedit("ni".into(), Some((2, 2)), Vec::new()));
        rt.frame(0.016);
        key(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("command-search"));
        rt.ime(rune::Ime::Preedit(String::new(), None, Vec::new()));
        rt.frame(0.016);
        key(&mut rt, Key::Escape);
        assert_eq!(focused(&rt, "menu-help"), (true, true));
        key(&mut rt, Key::Enter);
        assert_eq!(rt.state.menus.open, Some(Menu::Help));
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn alt_letter_opens_menu_and_item_mnemonic_activates() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        chord(&mut rt, "v", Mods::ALT);
        assert!(rt.find("menu-popup").is_some());
        assert_eq!(focused(&rt, "menu-view"), (true, true));
        key(&mut rt, Key::Text("n".into()));
        rt.frame(0.016);
        assert!(rt.state.page == Page::Notes);
        assert!(!rt.state.menus.is_open());
        Ok(())
    }

    #[test]
    fn alt_tap_arms_access_keys_and_alt_digit_does_not() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        alt(&mut rt, true);
        alt(&mut rt, false);
        assert_eq!(
            focused(&rt, "menu-file"),
            (true, true),
            "Alt tap focuses the first trigger with its keyboard ring"
        );
        key(&mut rt, Key::Right);
        assert_eq!(focused(&rt, "menu-edit"), (true, true));
        key(&mut rt, Key::Text("v".into()));
        assert!(rt.find("menu-popup").is_some());
        assert_eq!(focused(&rt, "menu-view"), (true, true));
        key(&mut rt, Key::Escape);
        rt.frame(0.016);
        assert!(!rt.state.menus.is_open());

        // Moving focus out of the bar cancels the armed access-key state: a
        // later bare V is ordinary input, not a hidden View-menu shortcut.
        alt(&mut rt, true);
        alt(&mut rt, false);
        assert!(rt.state.menus.access_keys_active());
        rt.click("arrangement");
        rt.frame(0.016);
        key(&mut rt, Key::Text("v".into()));
        rt.frame(0.016);
        assert!(rt.find("menu-popup").is_none());
        assert!(!rt.state.menus.access_keys_active());

        // Alt+1 remains the existing Notes-page shortcut: the digit cancels
        // tap detection, so releasing Alt must not arm the menu bar afterwards.
        alt(&mut rt, true);
        chord(&mut rt, "1", Mods::ALT);
        alt(&mut rt, false);
        assert!(rt.state.page == Page::Notes);
        assert!(!rt.state.menus.access_keys_active());
        assert_ne!(focused(&rt, "menu-file"), (true, true));
        Ok(())
    }

    fn accessible<'a>(tree: &'a TreeUpdate, key: &str) -> (NodeId, &'a Node) {
        tree.nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some(key))
            .map(|(id, node)| (*id, node))
            .unwrap_or_else(|| panic!("missing accessible element {key}"))
    }

    #[test]
    fn transport_menu_exposes_actions_loop_and_keyboard_focus() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        let tree = rt.accessibility_tree();
        for (key, label) in [("play", "Play"), ("stop", "Stop")] {
            let (_, button) = accessible(&tree, key);
            assert_eq!(button.role(), AkRole::Button);
            assert_eq!(button.label(), Some(label));
        }
        let (_, tempo) = accessible(&tree, "tempo");
        let (_, header_loop) = accessible(&tree, "loop");
        assert_eq!(header_loop.role(), AkRole::Switch);
        assert_eq!(header_loop.toggled(), Some(Toggled::True));
        assert_eq!(tempo.role(), AkRole::Slider);
        assert_eq!(
            tempo.numeric_value(),
            Some(rt.state.song.doc().tempo().get())
        );

        chord(&mut rt, "t", Mods::ALT);
        let tree = rt.accessibility_tree();
        let (id, trigger) = accessible(&tree, "menu-transport");
        assert_eq!(tree.focus, id);
        assert_eq!(trigger.role(), AkRole::MenuItem);
        assert_eq!(trigger.is_expanded(), Some(true));
        assert_eq!(trigger.controls(), &[accessible(&tree, "menu-popup").0]);
        assert!(accessible(&tree, "menu-view").1.controls().is_empty());
        key(&mut rt, Key::Down);
        let tree = rt.accessibility_tree();
        let (id, first) = accessible(&tree, "menu-play-stop");
        assert_eq!(tree.focus, id);
        assert_eq!(first.role(), AkRole::MenuItem);
        assert_eq!(first.label(), Some("Play / stop Space"));
        for _ in 0..3 {
            key(&mut rt, Key::Down);
        }
        let tree = rt.accessibility_tree();
        let (id, check) = accessible(&tree, "menu-loop");
        assert_eq!(tree.focus, id);
        assert_eq!(check.role(), AkRole::MenuItemCheckBox);
        assert_eq!(check.toggled(), Some(Toggled::True));
        key(&mut rt, Key::Enter);
        assert!(!rt.state.song.doc().loop_enabled());
        let tree = rt.accessibility_tree();
        assert_eq!(accessible(&tree, "loop").1.toggled(), Some(Toggled::False));
        let (id, trigger) = accessible(&tree, "menu-transport");
        assert_eq!(tree.focus, id);
        assert_eq!(trigger.is_expanded(), Some(false));
        assert!(trigger.controls().is_empty());
        chord(&mut rt, "t", Mods::ALT);
        let tree = rt.accessibility_tree();
        assert_eq!(
            accessible(&tree, "menu-loop").1.toggled(),
            Some(Toggled::False)
        );
        key(&mut rt, Key::Escape);
        key(&mut rt, Key::Command('k'));
        key(&mut rt, Key::Text("toggle loop".into()));
        let tree = rt.accessibility_tree();
        let (_, input) = accessible(&tree, "command-search");
        assert!(tree.nodes.iter().any(|(id, node)| {
            Some(*id) == input.active_descendant()
                && node.label() == Some("Toggle loop (currently off) L")
        }));
        key(&mut rt, Key::Enter);
        assert!(rt.state.song.doc().loop_enabled());
        Ok(())
    }

    #[test]
    fn transport_search_reports_the_enter_target_without_moving_the_caret() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        // Render the same playing snapshot the transport header consumes.
        rt.state.playing = true;
        rt.frame(0.);
        key(&mut rt, Key::Command('k'));
        key(&mut rt, Key::Text("playback".into()));
        key(&mut rt, Key::Down);
        let tree = rt.accessibility_tree();
        let (id, input) = accessible(&tree, "command-search");
        let (list_id, list) = accessible(&tree, "command-results");
        assert_eq!(tree.focus, id);
        assert_eq!(input.role(), AkRole::EditableComboBox);
        assert_eq!(input.controls(), &[list_id]);
        assert_eq!(list.role(), AkRole::ListBox);
        let (_, stop) = accessible(&tree, "command-0");
        let (pause_id, pause) = accessible(&tree, "command-1");
        assert_eq!(stop.label(), Some("Stop playback Space"));
        assert_eq!(stop.is_selected(), Some(false));
        assert_eq!(pause.role(), AkRole::ListBoxOption);
        assert_eq!(pause.label(), Some("Pause playback Shift+Space"));
        assert_eq!(pause.is_selected(), Some(true));
        assert_eq!(input.active_descendant(), Some(pause_id));
        key(&mut rt, Key::Text("zzz".into()));
        let tree = rt.accessibility_tree();
        let (id, input) = accessible(&tree, "command-search");
        assert_eq!(tree.focus, id);
        assert_eq!(input.is_expanded(), Some(false));
        assert!(input.controls().is_empty());
        assert_eq!(input.active_descendant(), None);
        Ok(())
    }

    #[test]
    fn toggles_reflect_and_flip_real_state() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.frame(0.);
        assert!(rt.state.follow);
        rt.click("menu-view");
        // Follow is below the fold at 720px tall. Keyboard navigation uses
        // the menu's scroll-into-view path, so this also exercises the long
        // View menu rather than depending on every row being clickable at
        // once.
        key(&mut rt, Key::End);
        for _ in 0..4 {
            key(&mut rt, Key::Up);
        }
        assert_eq!(rt.presented_focus_key(), Some("menu-follow"));
        key(&mut rt, Key::Enter);
        rt.frame(0.016);
        assert!(!rt.state.follow);
        assert!(!rt.state.menus.is_open());
        // Afterglow ships with the loop on; the menu check reflects that and
        // activation flips it.
        assert!(rt.state.song.doc().loop_enabled());
        rt.click("menu-transport");
        rt.click("menu-loop");
        rt.frame(0.016);
        assert!(!rt.state.song.doc().loop_enabled());
        // Undo enabled state tracks the edit history.
        rt.click("menu-edit");
        assert!(rt.find("edit-undo").is_some());
        rt.click("edit-undo");
        rt.frame(0.016);
        assert!(rt.state.song.doc().loop_enabled());
        Ok(())
    }

    #[test]
    fn every_menu_label_fits_before_its_shortcut_column() {
        // Regression: "Developer diagnostics" ran into its F12 hint (reported
        // at 125% scaling). The hint column right-aligns by a worst-case
        // estimate and the label budget derives from it — walk every real
        // entry in every menu so a future longer label or shorter width
        // fails here instead of colliding on screen.
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let s = Studio::new(crate::Score::load(&path, true).unwrap());
        for (menu, _) in MENUS.into_iter().chain([(Menu::AddTrack, "Add Track")]) {
            for entry in entries(&s, menu) {
                let Entry::Item(item) = entry else { continue };
                let (_sc_x, max_chars) =
                    hint_layout(WIDTH, &crate::commands::shortcut(item.shortcut));
                assert!(
                    item.label.chars().count() <= max_chars,
                    "{menu:?} item {:?} ({} chars) exceeds its budget of {max_chars} before the {:?} hint",
                    item.label,
                    item.label.chars().count(),
                    item.shortcut,
                );
            }
        }
    }
}
