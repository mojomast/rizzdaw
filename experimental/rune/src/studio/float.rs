//! Floating panels: detach a zone panel into its own native shared window.
//!
//! Uses the framework's `Tx::open_shared_window`: the floating window shares
//! the same `Studio` state, so edits, meters and selection stay live in both
//! windows without any synchronisation code. Closing the float re-docks the
//! panel automatically via the spec's `on_close`.
//!
//! Poll ownership: each panel's poll runs in exactly one window. While a
//! panel is floated the main window skips its poll (meters, preview import
//! machinery) and the float window runs it instead, so nothing is consumed
//! twice and closing the float hands polling back to the main window.
use super::layout::{BottomTab, Layout, SavedPlacement};
use super::{Palette, Studio, browser, fx, mix};
use rizzdaw_rune::design::tooltip;
use rune::{Cx, El, SharedWindowSpec, Tx};

#[cfg(feature = "workspace-experimental")]
#[path = "float/group.rs"]
mod group;
#[cfg(feature = "workspace-experimental")]
#[path = "float/placement.rs"]
mod placement;
#[cfg(feature = "workspace-experimental")]
#[path = "float/transfer.rs"]
mod transfer;
#[cfg(feature = "workspace-experimental")]
pub(crate) use group::{GroupState, SavedGroup, detached_page, project_replaced, recovery};

// Studio overrides Rune's default "main" key with App::window_key in bin/studio.rs.
const PRIMARY_KEY: &str = "studio-main";

/// Which panel a float window hosts. Keys double as shared-window keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Mixer,
    Devices,
    Editor,
    Browser,
}

impl Panel {
    pub fn key(self) -> &'static str {
        match self {
            Panel::Mixer => "float-mixer",
            Panel::Devices => "float-devices",
            Panel::Editor => "float-editor",
            Panel::Browser => "float-browser",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Panel::Mixer => "RizzDAW — Mixer",
            Panel::Devices => "RizzDAW — Devices",
            Panel::Editor => "RizzDAW — Editor",
            Panel::Browser => "RizzDAW — Browser",
        }
    }
    /// Short catalogue title for the Studio surface picker (UIW27). The
    /// native window title keeps the application name.
    #[cfg(feature = "workspace-experimental")]
    pub fn catalogue_title(self) -> &'static str {
        match self {
            Panel::Mixer => "Mixer",
            Panel::Devices => "Devices",
            Panel::Editor => "Editor dock",
            Panel::Browser => "Browser",
        }
    }
    pub fn floated(self, s: &Studio) -> bool {
        match self {
            Panel::Mixer => s.layout.float_mixer,
            #[cfg(feature = "workspace-experimental")]
            Panel::Devices if s.float_group.joined() => true,
            Panel::Devices => s.layout.float_devices,
            Panel::Editor => s.layout.float_editor,
            Panel::Browser => s.layout.float_browser,
        }
    }
    fn set_floated(self, s: &mut Studio, value: bool) {
        match self {
            Panel::Mixer => {
                // The shared draft can own keys before its field ever receives focus.
                if s.layout.float_mixer && !value {
                    mix::discard_exact_entries(s);
                }
                s.layout.float_mixer = value;
            }
            Panel::Devices => s.layout.float_devices = value,
            Panel::Editor => s.layout.float_editor = value,
            Panel::Browser => s.layout.float_browser = value,
        }
    }
    pub fn from_bottom_tab(tab: BottomTab) -> Panel {
        match tab {
            BottomTab::Mixer => Panel::Mixer,
            BottomTab::Devices => Panel::Devices,
            BottomTab::Editor => Panel::Editor,
        }
    }
}

impl Panel {
    pub fn all() -> [Panel; 4] {
        [Panel::Mixer, Panel::Devices, Panel::Editor, Panel::Browser]
    }
    fn placement(self, s: &Studio) -> Option<SavedPlacement> {
        match self {
            Panel::Mixer => s.layout.placement_mixer,
            Panel::Devices => s.layout.placement_devices,
            Panel::Editor => s.layout.placement_editor,
            Panel::Browser => s.layout.placement_browser,
        }
    }
    pub(crate) fn from_window_key(key: Option<&str>) -> Option<Panel> {
        #[cfg(feature = "workspace-experimental")]
        let key = key.map(group::base_key);
        Panel::all().into_iter().find(|p| Some(p.key()) == key)
    }
}

pub fn encode_placement(p: rune::WindowPlacement) -> SavedPlacement {
    SavedPlacement {
        position: p.position,
        content_size: p.content_size,
        scale: p.scale,
        maximized: p.maximized,
        full_screen: p.full_screen,
        restore: p.restore,
    }
}

/// Pub wrapper for startup restoration in main; see [`decode_placement`].
pub fn decode_placement_pub(s: SavedPlacement) -> rune::WindowPlacement {
    decode_placement(s)
}

fn decode_placement(s: SavedPlacement) -> rune::WindowPlacement {
    rune::WindowPlacement {
        position: s.position,
        content_size: s.content_size,
        scale: s.scale,
        maximized: s.maximized,
        full_screen: s.full_screen,
        restore: s.restore,
        ..rune::WindowPlacement::default()
    }
}

// Rune checks titlebar reachability on the connected displays. Keep negative
// desktop coordinates, but never request an unbounded surface from layout.json.
// Windows may use the normal frame in `restore` instead of `content_size`.
fn usable_float_placement(saved: &SavedPlacement) -> bool {
    // Allow an 8K desktop or a wide multi-display strip, not a 16K square.
    let valid = |(w, h): (u32, u32)| {
        u64::from(w) * u64::from(h) <= 8192 * 4320
            && [w, h].into_iter().all(|n| {
                (1..=16_384).contains(&n)
                    && (1.0..=16_384.0).contains(&(f64::from(n) / saved.scale))
            })
    };
    valid(saved.content_size) && saved.restore.is_none_or(|(_, size)| valid(size))
}

/// An unbound Tx or an unrelated shared window owns no Studio placement slot.
fn store_placement(layout: &mut Layout, key: Option<&str>, saved: SavedPlacement) {
    let slot = if key == Some(PRIMARY_KEY) {
        &mut layout.placement_main
    } else {
        match Panel::from_window_key(key) {
            Some(Panel::Mixer) => &mut layout.placement_mixer,
            Some(Panel::Devices) => &mut layout.placement_devices,
            Some(Panel::Editor) => &mut layout.placement_editor,
            Some(Panel::Browser) => &mut layout.placement_browser,
            None => return,
        }
    };
    *slot = Some(saved);
    layout.mark();
}

/// Only the primary window can consume the one-shot startup fit.
pub fn record_placement(s: &mut Studio, placement: rune::WindowPlacement, tx: &mut Tx) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if tx.window_key() != Some(PRIMARY_KEY) && !group::current(s, tx.window_key()) {
        return false;
    }
    if tx.window_key() == Some(PRIMARY_KEY) {
        super::fit::on_placement(s, &placement, tx);
    }
    let saved = encode_placement(placement);
    let panel = Panel::from_window_key(tx.window_key());
    // Minimize can report an iconic position or a zero-size surface. It
    // invalidates a drop target, but must not replace the last usable frame.
    #[cfg(feature = "workspace-experimental")]
    if let Some(panel) = panel
        && !s.float_group.grip.placement(panel, placement)
    {
        return false;
    }
    if panel.is_some() && (placement.minimized || !usable_float_placement(&saved)) {
        return false;
    }
    #[cfg(feature = "workspace-experimental")]
    if let Some(panel) = panel {
        match s.float_group.grip.fit_once(panel, placement) {
            placement::Action::Wait => return false,
            placement::Action::Correct(size) => {
                if panel == Panel::Mixer {
                    let (mw, mh) = group::MIXER_MIN;
                    tx.set_window_size_limits(Some((mw.min(size.0), mh.min(size.1))), None);
                }
                if size != placement.logical_content_size() {
                    tx.resize_window_instant(size);
                }
                tx.center_window();
                return false;
            }
            placement::Action::Store => {}
        }
    }
    store_placement(&mut s.layout, tx.window_key(), saved);
    false
}

/// Reopen panels once, on the first Studio poll after leaving Welcome.
pub fn restore_floats(s: &mut Studio, tx: &mut Tx) {
    restore_floats_with(s, tx, || {
        std::env::args().skip(1).any(|a| a.starts_with("--"))
    });
}

fn restore_floats_with(s: &mut Studio, tx: &mut Tx, suppressed: fn() -> bool) {
    // Welcome's backing song isn't the user's selection. Leave both layout
    // and one-shot group intent intact through a recent-project replacement.
    if s.welcome.is_some() {
        return;
    }
    #[cfg(feature = "workspace-experimental")]
    let group_ratio = group::take_restore(s);
    #[cfg(feature = "workspace-experimental")]
    group::reconcile(s);
    if s.layout.floats_restored {
        return;
    }
    s.layout.floats_restored = true;
    // Shared-window creation is unsupported under the framework's script
    // harnesses (`--script` / `--window-script` overflow the harness), so
    // tooling invocations — anything carrying a `--flag` — skip restoration.
    // Normal launches never pass flags beyond the project path.
    if suppressed() {
        #[cfg(feature = "workspace-experimental")]
        if group_ratio.is_some() {
            // No host will own the restored Mixer or its poll in this run.
            s.layout.float_mixer = false;
        }
        return;
    }
    for panel in Panel::all() {
        #[cfg(feature = "workspace-experimental")]
        if s.float_handles.contains_key(group::owner(s, panel).key()) {
            continue;
        }
        if panel.floated(s) {
            // Restore without stealing focus from the primary window.
            panel.set_floated(s, false);
            detach(s, panel, tx, true);
            #[cfg(feature = "workspace-experimental")]
            if panel == Panel::Mixer
                && let Some(ratio) = group_ratio
            {
                group::restore(s, ratio);
            }
        }
    }
}

fn view_for(panel: Panel) -> fn(&Studio, &mut Cx<Studio>) -> El {
    match panel {
        #[cfg(feature = "workspace-experimental")]
        Panel::Mixer => group::view,
        #[cfg(not(feature = "workspace-experimental"))]
        Panel::Mixer => mixer_view,
        Panel::Devices => devices_view,
        Panel::Editor => editor_view,
        Panel::Browser => browser_view,
    }
}

fn configure_help(s: &Studio, cx: &mut Cx<Studio>) {
    cx.help_look(s.direction().tokens().help_look());
}

#[cfg(not(feature = "workspace-experimental"))]
fn mixer_view(s: &Studio, cx: &mut Cx<Studio>) -> El {
    configure_help(s, cx);
    let (w, h) = cx.window_size();
    frame(s, w, h, Panel::Mixer, mix::view(s, w, h - 32.))
}

fn devices_view(s: &Studio, cx: &mut Cx<Studio>) -> El {
    #[cfg(feature = "workspace-experimental")]
    if !group::current(s, cx.window_key()) || s.float_group.joined() {
        return rune::el();
    }
    configure_help(s, cx);
    let (w, h) = cx.window_size();
    frame(s, w, h, Panel::Devices, fx::view(s, w, h - 32.))
}

fn editor_view(s: &Studio, cx: &mut Cx<Studio>) -> El {
    #[cfg(feature = "workspace-experimental")]
    if !group::owns(s, Panel::Editor, cx.window_key()) {
        return rune::el();
    }
    configure_help(s, cx);
    let (w, h) = cx.window_size();
    let p = Palette::new(s.style, w, h, cx.env().scale);
    frame(
        s,
        w,
        h,
        Panel::Editor,
        super::bottom::editor_pub(s, &p, w, h - 32.),
    )
    .on_window_focus(|s: &mut Studio, focused, tx| {
        #[cfg(feature = "workspace-experimental")]
        if !group::owns(s, Panel::Editor, tx.window_key()) {
            return;
        }
        // Native deactivation retains the text field's logical focus in Rune.
        if !focused && cancel_inspector(s, true) {
            tx.instant();
        }
    })
}

// Only one contextual inspector is mounted. Never transfer an unsubmitted
// text edit (or its snapshot) across the native window boundary.
fn cancel_inspector(s: &mut Studio, floating: bool) -> bool {
    let renamed = s.edit.rename_entry.take().is_some();
    s.edit.cancel_fade(floating) || renamed
}

fn shared_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if s.project_path.active() {
        return true;
    }
    // The page belongs to the primary window. Don't let its edit::shortcut
    // fallback or Consolidate act on a whole clip when Delete, Cut, etc.
    // came from the floating Editor (including its chrome). Decline rather
    // than consume: Rune may still offer the key to the local grid or field.
    if Panel::from_window_key(tx.window_key()) == Some(Panel::Editor) {
        match &event.key {
            Key::Delete
            | Key::Command('a' | 'c' | 'x' | 'v' | 'd' | 'j' | '+' | '=' | '-' | '0') => {
                return false;
            }
            Key::Text(k) if k == "s" || k == "l" || k == "i" => return false,
            _ => {}
        }
    }
    crate::studio_key(s, event, tx)
}

fn shared_key_up(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    // A preview note can predate the dialog. Always service its release,
    // then keep any remaining key-up out of the panel's controls.
    crate::forge::keybed::physical_up(s, event, tx)
        || crate::typing::up(s, event, tx)
        || s.project_path.active()
}

// The path field (including a MIDI chooser fallback initiated here) lives in
// studio-main. Leave the actual panel mounted and its poll owner unchanged.
// Rune's native event hook isn't used by headless or accessibility actions.
fn path_guard(s: &Studio, root: El, w: f32, h: f32) -> El {
    if !s.project_path.active() {
        return root;
    }
    let p = Palette::new(s.style, w, h, 1.);
    root.inert().child(
        rune::el()
            .key("float-project-path")
            .absolute(0., 0.)
            .size(w, h)
            .fill(p.bg.alpha(0.8))
            .center()
            .on_mount(|_: &mut Studio, tx| tx.cancel_pointer())
            .child(
                p.label(
                    "Finish entering the path in the main window",
                    14.,
                    600.,
                    p.ink,
                )
                .w((w - 24.).clamp(1., 320.))
                .wrap(),
            ),
    )
}

// Guard the interval before the shared window commits its inert tree too.
// Lifecycle events, including native close/redock, must still reach Rune.
#[cfg(not(target_arch = "wasm32"))]
fn shared_event(s: &mut Studio, event: &rune::WindowEvent, tx: &mut Tx) -> bool {
    if !event.is_consumable() {
        return false;
    }
    #[cfg(feature = "workspace-experimental")]
    if !group::current(s, tx.window_key()) {
        return true;
    }
    if !s.project_path.active() || matches!(event, rune::WindowEvent::Key(key) if !key.pressed) {
        return false;
    }
    tx.cancel_pointer();
    true
}

fn browser_view(s: &Studio, cx: &mut Cx<Studio>) -> El {
    #[cfg(feature = "workspace-experimental")]
    if !group::owns(s, Panel::Browser, cx.window_key()) {
        return rune::el();
    }
    configure_help(s, cx);
    let (w, h) = cx.window_size();
    let p = Palette::new(s.style, w, h, cx.env().scale);
    frame(s, w, h, Panel::Browser, browser::view(s, &p, w, h - 32.))
}

/// Shared-window chrome: a slim strip with a dock-back button above the panel.
/// Flex layout — no absolute pixel math — so the strip is correct at any size
/// and scale; the panel title lives in the native titlebar, not duplicated here.
fn frame(s: &Studio, w: f32, h: f32, panel: Panel, content: El) -> El {
    const STRIP: f32 = 32.0;
    let p = Palette::new(s.style, w, h, 1.);
    let hint = p.label("floating — close or dock to reattach", 11., 500., p.dim);
    #[cfg(feature = "workspace-experimental")]
    let hint = if panel == Panel::Devices {
        group::grip::controls(s, &p).unwrap_or(hint)
    } else {
        hint
    };
    let root = rune::col()
        .key(format!("{}-window", panel.key()))
        .size(w, h)
        .fill(p.bg)
        // Shared windows have separate roots, so the main window's inherited
        // hover curves do not reach their embedded panels.
        .hover_motion_within(super::art::hover_enter(), super::art::hover_exit())
        .child(
            rune::row()
                .key("float-strip")
                .w_full()
                .h(STRIP)
                .px(10.0)
                .center()
                .fill(p.panel)
                .child(hint)
                .child(rune::spacer())
                .child(
                    tooltip(
                        p.control("float-dock", "Dock", 68., false, |_| {})
                            .on_press(|_s: &mut Studio, tx: &mut Tx| {
                                // close_window triggers on_close, which clears the flag.
                                tx.close_window();
                            }),
                        "Re-dock this panel into the main window",
                    )
                    .label("Re-dock this panel into the main window"),
                ),
        )
        .child(content);
    #[cfg(feature = "workspace-experimental")]
    let root = group::grip::observe(root, panel);
    path_guard(s, root, w, h)
}

fn mixer_poll(s: &mut Studio, _dt: f64, tx: &mut Tx) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if !s.layout.float_mixer || !group::owns(s, Panel::Mixer, tx.window_key()) {
        return false;
    }
    let finished = mix::poll(s, tx) | fx::exact::poll(s, tx);
    // Strip-meter ballistics advance inside the view build, which only re-runs
    // when this window repaints. The main window's playback loop updates the
    // shared telemetry but does not by itself repaint shared windows, so the
    // float must keep waking at console rate or its meters freeze mid-playback.
    if s.playing || s.pending > 0 || crate::forge::monitor_live(s) {
        tx.wake_after(std::time::Duration::from_millis(16));
        return true;
    }
    finished
}

fn browser_poll(s: &mut Studio, _dt: f64, tx: &mut Tx) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if !s.layout.float_browser || !group::owns(s, Panel::Browser, tx.window_key()) {
        return false;
    }
    browser::poll(s, tx)
}

fn no_poll(_s: &mut Studio, _dt: f64, _tx: &mut Tx) -> bool {
    false
}

fn poll_for(panel: Panel) -> fn(&mut Studio, f64, &mut Tx) -> bool {
    match panel {
        Panel::Mixer => mixer_poll,
        Panel::Browser => browser_poll,
        Panel::Devices => |s, _, tx| fx::exact::poll(s, tx),
        _ => no_poll,
    }
}

#[cfg(not(feature = "workspace-experimental"))]
fn close_mixer(s: &mut Studio, _tx: &mut Tx) {
    Panel::Mixer.set_floated(s, false);
    s.layout.mark();
}
#[cfg(not(feature = "workspace-experimental"))]
fn close_devices(s: &mut Studio, _tx: &mut Tx) {
    Panel::Devices.set_floated(s, false);
    s.layout.mark();
}
#[cfg(not(feature = "workspace-experimental"))]
fn close_editor(s: &mut Studio, _tx: &mut Tx) {
    cancel_inspector(s, true);
    Panel::Editor.set_floated(s, false);
    s.layout.mark();
}
#[cfg(not(feature = "workspace-experimental"))]
fn close_browser(s: &mut Studio, _tx: &mut Tx) {
    Panel::Browser.set_floated(s, false);
    s.layout.mark();
}

#[cfg(not(feature = "workspace-experimental"))]
fn close_for(panel: Panel) -> fn(&mut Studio, &mut Tx) {
    match panel {
        Panel::Mixer => close_mixer,
        Panel::Devices => close_devices,
        Panel::Editor => close_editor,
        Panel::Browser => close_browser,
    }
}

/// Detach `panel` into its own window, or focus the window when already floating.
pub fn float(s: &mut Studio, panel: Panel, tx: &mut Tx) {
    if s.welcome.is_some() {
        return;
    }
    if panel.floated(s) {
        #[cfg(feature = "workspace-experimental")]
        let panel = group::owner(s, panel);
        tx.focus_window(
            s.float_handles
                .get(panel.key())
                .map_or(panel.key(), rune::WindowHandle::key),
        );
        return;
    }
    detach(s, panel, tx, false);
}

fn detach(s: &mut Studio, panel: Panel, tx: &mut Tx, inactive: bool) {
    #[cfg(feature = "workspace-experimental")]
    if panel == Panel::Editor && crate::workspace::active(s) && !crate::workspace::can_leave(s) {
        return;
    }
    if panel == Panel::Editor {
        cancel_inspector(s, false);
    }
    panel.set_floated(s, true);
    s.layout.mark();
    open_host(s, panel, tx, inactive);
}

fn open_host(s: &mut Studio, panel: Panel, tx: &mut Tx, inactive: bool) {
    #[cfg(feature = "workspace-experimental")]
    let key = group::open_key(s, panel);
    #[cfg(not(feature = "workspace-experimental"))]
    let key = panel.key();
    let mut spec = SharedWindowSpec::new(key, panel.title(), (920., 640.), view_for(panel))
        .poll(poll_for(panel))
        .on_placement(record_placement);
    #[cfg(not(target_arch = "wasm32"))]
    {
        spec = spec.on_window_event(shared_event);
    }
    #[cfg(feature = "workspace-experimental")]
    {
        spec = group::configure(spec, panel).on_close(group::close);
    }
    #[cfg(not(feature = "workspace-experimental"))]
    {
        spec = spec
            .on_close(close_for(panel))
            .on_key(shared_key)
            .on_key_capture(|s, event, tx| {
                s.project_path.active() || crate::studio_key_capture(s, event, tx)
            })
            .on_key_up_capture(shared_key_up)
            .on_focus(|s, focused, tx| {
                if !focused {
                    fx::exact::blur(s, tx);
                }
                crate::typing::focus(s, focused);
            });
    }
    if let Some(saved) = panel.placement(s).filter(usable_float_placement) {
        spec = spec.window_placement(decode_placement(saved));
    }
    if inactive {
        spec = spec.open_inactive();
    }
    let handle = tx.open_shared_window(spec);
    #[cfg(feature = "workspace-experimental")]
    s.float_group.grip.open(panel, handle.key());
    s.float_handles.insert(panel.key(), handle);
}

/// Toggle a panel's floating state: detach when docked, close the float window
/// (which re-docks through `on_close`) when floating. When the float is already
/// open but its handle was lost (older session restore), falls back to focusing it.
pub fn toggle_float(s: &mut Studio, panel: Panel, tx: &mut Tx) {
    if s.welcome.is_some() {
        return;
    }
    #[cfg(feature = "workspace-experimental")]
    if panel == Panel::Devices && s.float_group.joined() {
        group::redock_devices(s);
        return;
    }
    if panel.floated(s) {
        if let Some(handle) = s.float_handles.get(panel.key()) {
            #[cfg(feature = "workspace-experimental")]
            s.float_group.request_close(panel);
            handle.close();
        } else {
            tx.focus_window(panel.key());
        }
    } else {
        float(s, panel, tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Runtime};
    use std::sync::Arc;

    #[test]
    fn closing_floating_mixer_releases_hidden_exact_entry() -> anyhow::Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        for mounted in [false, true] {
            let mut s = Studio::new(crate::Score::load(&path, true)?);
            s.switch(crate::Page::Arrange);
            s.layout = Default::default();
            s.layout.bottom_open = false;
            s.ui_zoom = 1.;
            let before = s.song.doc().clone();
            let depth = s.song.ctl.undo_stack().undo_len();
            let id = before.tracks()[0].id();
            let size = (1280., 800.);
            let mut rt =
                crate::studio_input(rune::AppSpec::without_init("Studio", size, crate::view), s)
                    .headless_runtime(size, Env::new(true, 1.));
            rt.frame(0.);
            rt.update(|s, tx| float(s, Panel::Mixer, tx));
            rt.frame(0.016);
            let host = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
            rt.with_window(&host, |w| {
                w.window_focus(true);
                w.frame(0.016);
                w.click(&format!("mix-readout-volume-{id}"));
                if mounted {
                    w.frame(0.016);
                    assert_eq!(
                        w.presented_focus_key(),
                        Some(format!("mix-entry-volume-{id}").as_str())
                    );
                    w.paste("-9");
                    w.frame(0.016);
                }
                assert!(mix::exact_entry_open(&w.state));
            })
            .unwrap();
            assert!(rt.request_close_window(&host));
            rt.frame(0.016);
            assert!(!rt.state.layout.float_mixer && rt.find("mix-bank").is_none());
            assert!(!mix::exact_entry_open(&rt.state));
            rt.window_focus(true);
            rt.update(|_, tx| tx.focus("arrangement", true));
            rt.frame(0.016);
            rt.update(|s, tx| {
                let digit = KeyEvent::from(Key::Text("7".into()));
                assert!(!mix::capture_entry_key(s, &digit, tx));
            });
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        }
        Ok(())
    }

    fn editor(mut studio: Studio) -> Runtime<Studio> {
        studio.layout.bottom_open = true;
        studio.layout.bottom_tab = BottomTab::Editor;
        let size = (1280., 800.);
        let mut rt = rune::AppSpec::without_init("Studio", size, crate::view)
            .with_state(studio)
            .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);
        rt.update(|s, tx| float(s, Panel::Editor, tx));
        rt.frame(0.016);
        rt
    }

    fn press(w: &mut Runtime<Studio>, key: Key) {
        let event = KeyEvent::from(key);
        w.key(event.clone());
        w.key_up(event);
        w.frame(0.016);
    }

    #[test]
    fn floating_roll_is_inert_during_path_entry_then_resumes_in_place() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Lead.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        let midi = dir.path().join("Lead.mid");
        // One E4 at 480 PPQ. The initial octave begins at C4 (60).
        std::fs::write(&midi, b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x0e\x81\x70\x92\x40\x60\x83\x60\x82\x40\0\0\xff\x2f\0")?;
        let track = s.song.doc().tracks()[0].id();
        s.song.ctl.import_midi(track, &midi)?;
        s.song.reindex();
        s.select_clip(0, 0);
        let before = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        let id = before.tracks()[0].clips()[0].id();
        let below = format!("notes-cell-{id}-59-0");
        let two_below = format!("notes-cell-{id}-58-0");
        let wheel_cell = format!("notes-cell-{id}-66-0");
        let mut rt = editor(s);
        let key = Panel::Editor.key();
        rt.with_window(key, |w| {
            w.set_viewport((1440., 800.), 1.);
            w.frame(0.016);
            w.settle_all();
            assert!(w.find(&format!("notes-cell-{id}-60-0")).is_some());
            assert!(w.find(&below).is_none());
        })
        .unwrap();
        let exercise = |w: &mut Runtime<Studio>| {
            let target = |w: &mut Runtime<Studio>, name: &str| {
                let (x, y) = w.find(name).unwrap();
                w.pointer_move(x, y);
                w.frame(0.016);
                let hit = w.element_at_with(x, y, rune::Pick::new().interactive(true));
                if w.state.project_path.active() {
                    assert!(
                        hit.is_none(),
                        "interactive target behind path dialog: {name}"
                    );
                } else {
                    assert_eq!(hit.expect("live roll target").key(), Some(name));
                }
                (x, y)
            };
            let (x, y) = target(w, "notes-pattern-1");
            w.pointer_down(x, y);
            w.frame(0.016);
            w.pointer_up(x, y);
            w.frame(0.016);
            // The grid centre can be a gutter. Aim at an empty cell after the
            // toolbar commit and pick a fresh wheel owner for each gesture.
            let (gx, gy) = target(w, &wheel_cell);
            assert!(w.contains("notes-grid", gx, gy));
            w.wheel_began();
            w.wheel_event(
                rune::WheelEvent::new(0., -120.)
                    .ticks(Some(-1.))
                    .notch(true)
                    .at(gx, gy),
            );
            w.frame(0.016);
            w.wheel_ended();
            w.frame(0.016);
        };
        rt.window_focus(true);
        rt.frame(0.016);
        rt.click("project-path-toggle");
        rt.frame(0.016);
        rt.click("project-open-path");
        rt.frame(0.016);
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("project-path"));
        rt.with_window(key, |w| {
            w.frame(0.016);
            assert!(
                w.elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some("notes-grid") && e.inert)
            );
            #[cfg(not(target_arch = "wasm32"))]
            w.update(|s, tx| {
                let ime = rune::WindowEvent::Ime(rune::Ime::Commit("曲".into()));
                assert!(shared_event(s, &ime, tx));
                assert!(!shared_event(s, &rune::WindowEvent::CloseRequested, tx));
            });
            exercise(w);
            assert!(Arc::ptr_eq(&before, w.state.song.doc()));
            press(w, Key::Command('z'));
            assert!(w.find(&below).is_none());
        })
        .unwrap();
        assert!(rt.state.project_path.active());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        rt.click("project-path-cancel");
        rt.frame(0.016);
        assert!(!rt.state.project_path.active());
        rt.with_window(key, |w| {
            w.window_focus(true);
            w.frame(0.016);
            assert!(w.find(&below).is_none());
            exercise(w);
            assert!(w.find(&below).is_some());
            assert!(
                w.find(&two_below).is_none(),
                "one notch scrolls exactly one pitch"
            );
        })
        .unwrap();
        let clip = &rt.state.song.doc().tracks()[0].clips()[0];
        assert_eq!(crate::Controller::midi_grid(clip)?.notes[0].key, 65);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

        rt.window_focus(true);
        rt.frame(0.016);
        rt.click("project-open-path");
        rt.frame(0.016);
        assert!(rt.request_close_window(key));
        rt.frame(0.016);
        assert!(rt.state.project_path.active());
        assert!(!rt.state.layout.float_editor);
        assert!(rt.find("project-path").is_some());
        Ok(())
    }

    #[test]
    fn floating_editor_delete_targets_a_drum_step_never_the_arranged_clip() -> anyhow::Result<()> {
        // Drum edits print WAV siblings. Keep them beside a private project.
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Beat.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let id = song.ctl.add_drum_track()?;
        song.ctl.set_drum_step(id, 0, 0, 93)?;
        let mut studio = Studio::new(song);
        studio.select_clip(studio.song.doc().tracks().len() - 1, 0);
        let mut rt = editor(studio);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.with_window(Panel::Editor.key(), |w| {
            w.window_focus(true);
            w.frame(0.);
            assert!(w.state.page == crate::Page::Arrange);
            w.update(|_, tx| tx.focus("float-dock", true));
            w.frame(0.016);
            assert_eq!(w.presented_focus_key(), Some("float-dock"));
            for key in [
                Key::Delete,
                Key::Command('x'),
                Key::Command('d'),
                Key::Text("i".into()),
            ] {
                press(w, key);
                assert!(Arc::ptr_eq(&before, w.state.song.doc()));
                assert!(w.state.layout.bottom_open);
                assert_eq!(w.state.song.ctl.undo_stack().undo_len(), depth);
            }

            w.update(|_, tx| tx.focus("drum-steps", true));
            w.frame(0.016);
            assert_eq!(w.presented_focus_key(), Some("drum-steps"));
            press(w, Key::Delete);
            assert_eq!(w.state.song.ctl.drum_rack(id).unwrap().pads[0].steps[0], 0);
            assert_eq!(w.state.song.ctl.undo_stack().undo_len(), depth + 1);
            press(w, Key::Command('z'));
        })
        .unwrap();
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.drum_rack(id)?.pads[0].steps[0], 93);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[test]
    fn floating_rename_draft_does_not_survive_blur_or_redock() -> anyhow::Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut rt = editor(Studio::new(crate::Score::load(&path, true)?));
        let before = rt.state.song.doc().clone();
        rt.with_window(Panel::Editor.key(), |w| {
            let rename = |w: &mut Runtime<Studio>| {
                w.window_focus(true);
                w.frame(0.016);
                w.click("inspector-name");
                w.frame(0.016);
                w.paste("Unsubmitted");
                w.frame(0.016);
                assert_eq!(
                    w.state.edit.rename_entry.as_ref().unwrap().edit.text,
                    "Unsubmitted"
                );
            };
            rename(w);
            w.window_focus(false);
            w.frame(0.016);
            assert!(w.state.edit.rename_entry.is_none());
            rename(w);
        })
        .unwrap();
        assert!(rt.request_close_window(Panel::Editor.key()));
        rt.frame(0.016);
        assert!(!rt.state.layout.float_editor);
        assert!(rt.state.edit.rename_entry.is_none());
        assert!(rt.find("inspector-name").is_some());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn float_restore_accepts_negative_monitors_but_rejects_invalid_surface_sizes() {
        let saved = SavedPlacement {
            position: (-1900, -120),
            content_size: (1380, 960),
            scale: 1.5,
            ..Default::default()
        };
        assert!(usable_float_placement(&saved));
        for bad in [
            SavedPlacement { scale: 0., ..saved },
            SavedPlacement {
                content_size: (0, 960),
                ..saved
            },
            SavedPlacement {
                content_size: (16_384, 16_384),
                ..saved
            },
            SavedPlacement {
                restore: Some((saved.position, (u32::MAX, 960))),
                ..saved
            },
        ] {
            assert!(!usable_float_placement(&bad));
        }
    }

    fn positions(layout: &Layout) -> [Option<(i32, i32)>; 5] {
        [
            layout.placement_main,
            layout.placement_mixer,
            layout.placement_devices,
            layout.placement_editor,
            layout.placement_browser,
        ]
        .map(|slot| slot.map(|saved| saved.position))
    }

    #[test]
    fn primary_and_float_keys_write_only_their_own_slot() {
        for (index, key) in [
            "studio-main",
            "float-mixer",
            "float-devices",
            "float-editor",
            "float-browser",
        ]
        .into_iter()
        .enumerate()
        {
            let mut layout = Layout::default();
            let saved = SavedPlacement {
                position: (-920, 100),
                ..Default::default()
            };
            store_placement(&mut layout, Some(key), saved);
            let mut expected = [None; 5];
            expected[index] = Some(saved.position);
            assert_eq!(positions(&layout), expected, "{key}");
            assert!(layout.dirty, "{key}");
        }
    }

    #[test]
    fn unbound_and_unknown_keys_leave_saved_placements_clean() {
        let mut layout = Layout::default();
        layout.placement_main = Some(SavedPlacement {
            position: (40, 80),
            ..Default::default()
        });
        let before = positions(&layout);
        for key in [None, Some("main"), Some("float-unknown"), Some("inspector")] {
            store_placement(&mut layout, key, SavedPlacement::default());
            assert_eq!(positions(&layout), before, "{key:?}");
            assert!(!layout.dirty, "{key:?}");
        }
    }
}
