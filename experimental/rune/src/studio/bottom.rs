//! Tabbed bottom slot — the multi-purpose lower zone of the unified window.
//!
//! One slot, three tabs: Editor (contextual clip editor following the
//! selection), Mixer, Devices. Mirrors the Studio One / Bitwig bottom-pane
//! pattern: content swaps rather than stacking, because vertical space is
//! the scarcest resource. Each tab can zoom to its full-page form.
use super::layout::BottomTab;
use super::{Page, Palette, Studio, drums, fx, mix, notes};
use rizzdaw_rune::controller::Controller;
use rizzdaw_rune::design::{tooltip, tooltip_keys};
use rune::{El, Tx, el};

/// Tab strip height in points at scale 1.0.
pub const TAB_STRIP: f32 = 36.0;
pub(super) const SPLITTER_HALF: f32 = 5.;

fn can_leave(s: &mut Studio) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::active(s) {
        return crate::workspace::can_leave(s);
    }
    let _ = s;
    true
}

pub fn toggle(s: &mut Studio) {
    if !can_leave(s) {
        return;
    }
    crate::timeline_tools::close(s);
    let closing_mixer = s.layout.bottom_open && s.layout.bottom_tab == BottomTab::Mixer;
    s.layout.bottom_open = !s.layout.bottom_open;
    if closing_mixer && !s.layout.bottom_open {
        mix::discard_exact_entries(s);
    }
    s.layout.mark();
}

pub fn select(s: &mut Studio, tab: BottomTab) {
    if !can_leave(s) {
        return;
    }
    let was =
        !crate::timeline_tools::mounted(s) && s.layout.bottom_open && s.layout.bottom_tab == tab;
    crate::timeline_tools::close(s);
    s.layout.bottom_tab = tab;
    s.bottom_tab_cursor = None;
    s.layout.bottom_open = true;
    if tab != BottomTab::Mixer {
        mix::discard_exact_entries(s);
    }
    s.layout.mark();
    if s.page != Page::Arrange {
        s.switch(Page::Arrange);
    }
    if was {
        // Pressing the shortcut for the already-active tab zooms to the full page.
        zoom(s, tab);
    }
}

pub fn zoom(s: &mut Studio, tab: BottomTab) {
    match tab {
        BottomTab::Mixer => s.switch(Page::Mixer),
        BottomTab::Devices => s.switch(Page::Devices),
        BottomTab::Editor => s.edit_selected(),
    }
}

pub fn view(s: &Studio, _cx: &mut rune::Cx<Studio>, p: &Palette, w: f32, h: f32) -> El {
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::active(s) {
        return crate::workspace::view(s, _cx, p, w, h);
    }
    let u = p.scale;
    let strip_h = TAB_STRIP * u;
    let content_h = (h - strip_h).max(1.0);
    let tab = s.layout.bottom_tab;
    let mut tree = el()
        .key("bottom-slot")
        .size(w, h)
        .fill(p.panel)
        .child(el().size(w, 1.).fill(p.dim).absolute(0., 0.).a11y_hidden());
    // The three tabs form one composite keyboard stop, matching the forge
    // dock pattern: the strip is the single focusable toolbar, the tabs are
    // its non-focusable children, Left/Right rove the cursor without
    // activating, and Enter activates. Clicking a tab activates directly.
    let active_index = tab_index(tab);
    let cursor_index = s.bottom_tab_cursor.map_or(active_index, tab_index);
    let cursor_key = tab_key_name(BottomTab::ALL[cursor_index]);
    let tab_w = if w < 1120. * u { 72. } else { 84. };
    let tabs_end = (10. + 3. * tab_w + 2. * 6.) * u;
    let face_y = 5. * u; // clear the splitter hit area
    let mut strip = el()
        .key("bottom-tabs")
        .role("toolbar")
        .label("Bottom panel tabs. Left and Right move between tabs; Enter activates.")
        .focusable(true)
        .on_key(tab_strip_key)
        .active_descendant(cursor_key.clone())
        .size(tabs_end, strip_h)
        .absolute(0., 0.);
    let mut x = 10.0 * u;
    for t in BottomTab::ALL {
        let tip = match t {
            BottomTab::Editor => "Show the selected clip editor",
            BottomTab::Mixer => "Show the mixer in the bottom panel",
            BottomTab::Devices => "Show the device rack in the bottom panel",
        };
        let key = tab_key_name(t);
        let mut face = p
            .control(&key, t.name(), tab_w, t == tab, move |s| select_keep(s, t))
            .focus_selected(t == tab)
            .focusable(false);
        if t != tab {
            face = face.fill(p.panel).border(1., p.panel);
        }
        if key == cursor_key {
            let ring = if t == tab { p.ink } else { p.accent };
            face = face.focus_ring_for("bottom-tabs", 2. * u, u, ring);
        }
        strip = strip.child(tooltip(face, tip).absolute(x, face_y));
        x += (tab_w + 6.) * u;
    }
    tree = tree.child(strip);
    let panel = super::float::Panel::from_bottom_tab(tab);
    let floated = panel.floated(s);
    // Budget from the right. An absent Compose leaves no empty action slot.
    let compose = cfg!(feature = "workspace-experimental")
        && tab == BottomTab::Editor
        && !floated
        && w >= 630. * u;
    let close_x = w - (10. + 64.) * u;
    let float_x = close_x - (14. + 64.) * u;
    let zoom_x = float_x - (6. + 80.) * u - if compose { (6. + 88.) * u } else { 0. };
    let context_x = tabs_end + 20. * u;
    let context_w = zoom_x - context_x - 12. * u;
    if tab == BottomTab::Editor
        && context_w >= 152. * u
        && let Some(track) = s.song.doc().tracks().get(s.track)
    {
        // Bound the two names independently so a long track never hides the clip.
        let name = format!("{:02}  {}", s.track + 1, track.name());
        let clip = track
            .clips()
            .get(s.clip)
            .map_or("No clip selected", |c| c.name());
        let track_w = (context_w * 0.45).min(280. * u);
        tree = tree.child(
            rune::row()
                .size(context_w, strip_h)
                .absolute(context_x, 0.)
                .center_y()
                .gap(8. * u)
                .child(
                    p.label(&name, 12., 550., p.dim)
                        .key("bottom-track-title")
                        .max_w(track_w)
                        .truncate_middle()
                        .help_when_truncated(name),
                )
                .child(p.label("/", 12., 500., p.dim).a11y_hidden())
                .child(
                    p.label(clip, 13., 650., p.ink)
                        .key("bottom-clip-title")
                        .max_w(context_w - track_w - 24. * u)
                        .truncate_middle()
                        .help_when_truncated(clip.to_owned()),
                ),
        );
    }
    let float_keys = match panel {
        super::float::Panel::Mixer => ["Ctrl", "Shift", "2"],
        super::float::Panel::Devices => ["Ctrl", "Shift", "3"],
        super::float::Panel::Editor => ["Ctrl", "Shift", "4"],
        super::float::Panel::Browser => ["Ctrl", "Shift", "7"],
    };
    let mut zoom_face = tooltip(
        p.control("bottom-zoom", "Full page", 80., false, move |s| {
            zoom(s, tab)
        }),
        "Open this panel as a full page",
    )
    .label("Open this panel as a full page");
    let float_tip = if floated {
        "Focus this panel's window"
    } else {
        "Detach this panel into its own window"
    };
    let float_label = if floated { "Focus" } else { "Float" };
    let float_face = p
        .control("bottom-float", float_label, 64., floated, |_| {})
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            super::float::float(s, panel, tx);
        })
        .label(float_tip);
    // The shortcut toggles docking; the open-window action only focuses it.
    let mut float_face = if floated {
        tooltip(float_face, float_tip)
    } else {
        tooltip_keys(float_face, float_tip, float_keys)
    };
    // Mount the separate Editor stops in the same order as their faces.
    if tab == BottomTab::Editor {
        tree = tree.child(zoom_face.absolute(zoom_x, face_y));
        #[cfg(feature = "workspace-experimental")]
        if compose {
            tree = tree.child(
                p.control(
                    "workspace-compose",
                    "Compose",
                    88.,
                    false,
                    crate::workspace::open,
                )
                .help("Edit Piano Roll and Forge side by side below the arrangement")
                .absolute(zoom_x + 86. * u, face_y),
            );
        }
        tree = tree.child(float_face.absolute(float_x, face_y));
    } else {
        let cursor = if s.bottom_float_cursor {
            float_face = float_face.focus_ring_for("bottom-actions", 2., 1., p.accent);
            "bottom-float"
        } else {
            zoom_face = zoom_face.focus_ring_for("bottom-actions", 2., 1., p.accent);
            "bottom-zoom"
        };
        tree = tree.child(
            el().key("bottom-actions")
                .role("toolbar")
                .label(format!("Panel actions. Left and Right select Full page or {float_label}; Enter activates."))
                .focusable(true)
                .active_descendant(cursor)
                .on_key(action_key)
                .size(float_x - zoom_x + 64. * u, strip_h)
                .absolute(zoom_x, 0.)
                .child(zoom_face.focusable(false).absolute(0., face_y))
                .child(float_face.focusable(false).absolute(float_x - zoom_x, face_y)),
        );
    }
    tree = tree.child(
        tooltip_keys(
            p.control("bottom-close", "Close", 64., false, |s| {
                super::mix::discard_exact_entries(s);
                s.layout.bottom_open = false;
                s.layout.mark();
            }),
            "Close the bottom panel",
            ["Tab"],
        )
        .label("Close the bottom panel  ·  Tab reopens it")
        .fill(p.panel)
        .border(1., p.panel)
        .absolute(close_x, face_y),
    );
    if floated {
        #[cfg(feature = "workspace-experimental")]
        return tree.child(
            el().size(w, content_h)
                .absolute(0., strip_h)
                .center()
                .child(super::float::recovery(s, p, panel, "bottom-redock")),
        );
        #[cfg(not(feature = "workspace-experimental"))]
        return tree.child(
            el().size(w, content_h).absolute(0., strip_h).child(
                p.label(
                    "Press Focus to bring the panel forward  ·  close its window to re-dock",
                    13.,
                    550.,
                    p.dim,
                )
                .absolute(18. * u, 18. * u),
            ),
        );
    }
    let content = match tab {
        BottomTab::Mixer => mix::view(s, w, content_h).absolute(0., strip_h),
        BottomTab::Devices => fx::view(s, w, content_h).absolute(0., strip_h),
        BottomTab::Editor => editor(s, p, w, content_h).absolute(0., strip_h),
    };
    tree.child(content)
}

/// Toggle the editor tab specifically: close the slot when it is already
/// showing the editor, otherwise open the slot on the editor tab.
pub fn select_keep_editor(s: &mut Studio) {
    if !can_leave(s) {
        return;
    }
    crate::timeline_tools::close(s);
    if s.layout.bottom_open && s.layout.bottom_tab == BottomTab::Editor {
        s.layout.bottom_open = false;
    } else {
        s.layout.bottom_tab = BottomTab::Editor;
        s.layout.bottom_open = true;
    }
    mix::discard_exact_entries(s);
    s.layout.mark();
    if s.layout.bottom_open && s.page != Page::Arrange {
        s.switch(Page::Arrange);
    }
}

fn action_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if !event.mods.is_empty() {
        return false;
    }
    let tab = s.layout.bottom_tab;
    match event.key {
        rune::Key::Left | rune::Key::Right => {
            s.bottom_float_cursor = !s.bottom_float_cursor;
            tx.instant();
        }
        rune::Key::Enter if s.bottom_float_cursor => {
            super::float::float(s, super::float::Panel::from_bottom_tab(tab), tx);
        }
        rune::Key::Enter => zoom(s, tab),
        _ => return false,
    }
    true
}

fn select_keep(s: &mut Studio, tab: BottomTab) {
    s.layout.bottom_tab = tab;
    s.bottom_tab_cursor = None;
    if tab != BottomTab::Mixer {
        mix::discard_exact_entries(s);
    }
    s.layout.mark();
}

fn tab_index(tab: BottomTab) -> usize {
    BottomTab::ALL.iter().position(|&t| t == tab).unwrap_or(0)
}

fn tab_key_name(tab: BottomTab) -> String {
    format!("bottom-tab-{}", tab.name().to_lowercase())
}

/// Key handling of the `bottom-tabs` composite strip: Left/Right rove the
/// cursor without activating, Enter activates the cursor tab. Focus stays on
/// the strip itself; the cursor only marks the active descendant. Unmodified
/// keys only — Shift+Tab and chords fall through to traversal and shortcuts.
fn tab_strip_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if event.mods.cmd || event.mods.alt || event.mods.ctrl || event.mods.logo || event.mods.shift {
        return false;
    }
    let active = tab_index(s.layout.bottom_tab);
    let cursor = s.bottom_tab_cursor.map_or(active, tab_index);
    match event.key {
        rune::Key::Left | rune::Key::Right => {
            let n = BottomTab::ALL.len();
            let next = if event.key == rune::Key::Left {
                (cursor + n - 1) % n
            } else {
                (cursor + 1) % n
            };
            s.bottom_tab_cursor = Some(BottomTab::ALL[next]);
            tx.instant();
            true
        }
        rune::Key::Enter => {
            select_keep(s, BottomTab::ALL[cursor]);
            tx.instant();
            true
        }
        _ => false,
    }
}

/// The editor tab follows the selection: MIDI clips get the piano roll,
/// drum-rack clips the step sequencer, audio clips the clip inspector.
fn editor(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    editor_pub(s, p, w, h)
}

/// Public for the floating editor window; see [`editor`].
pub fn editor_pub(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let clip = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .and_then(|t| t.clips().get(s.clip));
    match clip {
        Some(c) if Controller::midi_grid(c).is_ok() => notes::view(s, p, w, h),
        Some(c) if s.song.ctl.drum_rack(c.id()).is_ok() => drums::view(s, p, w, h),
        _ => p.detail(s, w, h),
    }
}

/// A single playable octave needs less space than the preset browser.
/// The user's splitter choice always wins, and Keep restores the editor.
pub(crate) fn visible_height(s: &Studio, u: f32, avail: f32) -> f32 {
    let height = s.layout.bottom_height(u, avail);
    if s.performance_take.active()
        && crate::timeline_tools::sounds_visible(s)
        && s.layout.automatic_editor_height()
    {
        height.min((avail * 0.44).clamp(168. * u, 230. * u))
    } else {
        height
    }
}

/// Start from the visible split, including any window constraint. A click or
/// a drag against a limit must leave the remembered height alone.
fn commit_height(s: &mut Studio, height: f32, u: f32, avail: f32) {
    s.layout.bottom_preview = None;
    let height = super::layout::Layout::clamp_bottom_height(height, u, avail);
    if height != visible_height(s, u, avail) {
        let layout = &mut s.layout;
        layout.set_bottom_tab_height(layout.bottom_tab, height / u);
        layout.mark();
    }
}

/// Horizontal splitter above the slot: drag or use arrows to resize,
/// double-click to collapse.
pub fn splitter(p: &Palette, w: f32, y: f32, avail: f32) -> El {
    let u = p.scale;
    tooltip(
        el().key("resize-bottom")
            .role("slider")
            .label("Bottom panel height")
            .focusable(true)
            .focus_ring(2., -2., p.accent)
            .cursor(rune::Cursor::ResizeNs)
            .size(w, 2. * SPLITTER_HALF * u)
            .absolute(0., y - SPLITTER_HALF * u)
            .center()
            .hover_fill(p.accent.alpha(0.22))
            .on_step(move |s: &mut Studio, delta, _| {
                let height = visible_height(s, u, avail) + delta as f32 * 12. * u;
                commit_height(s, height, u, avail);
            })
            .on_double_press(|s: &mut Studio, _tx: &mut rune::Tx| {
                if can_leave(s) {
                    super::mix::discard_exact_entries(s);
                    s.layout.bottom_open = false;
                    s.layout.mark();
                }
            })
            .on_drag(move |s: &mut Studio, d, tx| {
                let tab = s.layout.bottom_tab;
                if d.phase == rune::Phase::Down {
                    d.data = visible_height(s, u, avail);
                } else if !matches!(s.layout.bottom_preview, Some((t, _)) if t == tab) {
                    s.layout.bottom_preview = None;
                    return;
                }
                if d.cancelled() {
                    s.layout.bottom_preview = None;
                } else if d.phase == rune::Phase::Up {
                    commit_height(s, d.data - d.dy, u, avail);
                } else {
                    s.layout.bottom_preview = Some((tab, d.data - d.dy));
                }
                tx.instant();
            })
            .child(
                el().size(52. * u, 3. * u)
                    .radius(1.5)
                    .fill(p.dim)
                    .a11y_hidden(),
            ),
        "Drag or use arrow keys to resize the bottom panel; double-click to close it",
    )
}

/// Vertical splitter at the browser dock's right edge.
pub fn browser_splitter(p: &Palette, x: f32, y: f32, h: f32, w: f32) -> El {
    let u = p.scale;
    tooltip(
        el().key("resize-browser")
            .role("slider")
            .label("Browser width")
            .focusable(true)
            .focus_ring(2., -2., p.accent)
            .size(10. * u, h)
            .absolute(x - 5. * u, y)
            .center()
            .hover_fill(p.accent.alpha(0.22))
            .on_step(move |s: &mut Studio, delta, _| {
                s.layout.browser_width = (s.layout.browser_width + delta as f32 * 16.).max(200.);
                s.layout.mark();
            })
            .on_double_press(|s: &mut Studio, _tx: &mut rune::Tx| {
                s.layout.browser_open = false;
                s.layout.mark();
            })
            .on_drag(move |s: &mut Studio, d, tx| {
                if d.phase == rune::Phase::Down {
                    d.data = s.layout.browser_width;
                }
                s.layout.browser_width = if d.cancelled() {
                    d.data
                } else {
                    (d.data + d.dx / u).clamp(200., (w / u) * 0.5)
                };
                s.layout.mark();
                tx.instant();
            })
            .child(
                el().size(3. * u, 52. * u)
                    .radius(1.5)
                    .fill(p.dim)
                    .a11y_hidden(),
            ),
        "Drag to resize the browser; double-click to close it",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Score;
    use crate::layout::Layout;
    use rune::{Cx, Env, Runtime};
    use std::path::Path;

    fn studio_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            |s, cx: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                super::view(s, cx, &p, 1100., 300.)
            },
            (1100., 300.),
            Env::new(true, 1.),
        ))
    }

    #[test]
    fn tabs_swap_between_mixer_devices_and_editor() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        // Default tab is the contextual editor.
        assert_eq!(rt.state.layout.bottom_tab, BottomTab::Editor);
        rt.click("bottom-tab-mixer");
        rt.frame(0.016);
        assert_eq!(rt.state.layout.bottom_tab, BottomTab::Mixer);
        assert!(
            rt.find("mix-volume-master").is_some(),
            "the full mixer embeds into the bottom slot"
        );
        rt.click("bottom-tab-devices");
        rt.frame(0.016);
        assert_eq!(rt.state.layout.bottom_tab, BottomTab::Devices);
        assert!(
            rt.find("fx-track").is_some(),
            "the full device rack embeds into the bottom slot"
        );
        rt.click("bottom-tab-editor");
        rt.frame(0.016);
        assert_eq!(rt.state.layout.bottom_tab, BottomTab::Editor);
        Ok(())
    }

    #[test]
    fn embedded_mixer_edits_and_undoes() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.state.layout.bottom_tab = BottomTab::Mixer;
        rt.frame(0.0);
        let id = rt.state.song.doc().tracks()[1].id();
        let muted = rt.state.song.doc().tracks()[1].mute();
        rt.click(&format!("mix-mute-{id}"));
        rt.frame(0.016);
        assert_ne!(rt.state.song.doc().tracks()[1].mute(), muted);
        rt.state.run(|c| c.undo().map(drop));
        assert_eq!(rt.state.song.doc().tracks()[1].mute(), muted);
        Ok(())
    }

    #[test]
    fn close_discards_an_armed_mixer_exact_entry() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.click("bottom-tab-mixer");
        rt.frame(0.016);
        let id = rt.state.song.doc().tracks()[0].id();
        rt.click(&format!("mix-readout-volume-{id}"));
        rt.frame(0.016);
        assert!(mix::exact_entry_open(&rt.state));

        rt.click("bottom-close");
        rt.frame(0.016);
        assert!(!rt.state.layout.bottom_open);
        assert!(!mix::exact_entry_open(&rt.state));
        Ok(())
    }

    #[test]
    fn close_and_tab_keys_reopen() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        rt.click("bottom-close");
        rt.frame(0.016);
        assert!(!rt.state.layout.bottom_open);
        toggle(&mut rt.state);
        assert!(rt.state.layout.bottom_open);
        Ok(())
    }

    #[test]
    fn layout_persists_round_trip() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("rune-layout-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let mut layout = Layout::default();
        layout.browser_open = true;
        layout.browser_width = 377.0;
        layout.bottom_open = false;
        layout.set_bottom_tab_height(BottomTab::Editor, 251.0);
        layout.set_bottom_tab_height(BottomTab::Mixer, 388.0);
        layout.set_bottom_tab_height(BottomTab::Devices, 217.0);
        layout.bottom_tab = BottomTab::Devices;
        layout.theme = rizzdaw_rune::design::Direction::Technical;
        layout.accent = Some(rizzdaw_rune::design::Accent::Violet);
        layout.mark();
        // Bypass the debounce: first save has no prior instant.
        layout.save(&dir);
        let loaded = Layout::load(&dir);
        assert!(loaded.browser_open);
        assert_eq!(loaded.browser_width, 377.0);
        assert!(!loaded.bottom_open);
        assert_eq!(loaded.bottom_tab_height(BottomTab::Editor), 251.0);
        assert_eq!(loaded.bottom_tab_height(BottomTab::Mixer), 388.0);
        assert_eq!(loaded.bottom_tab_height(BottomTab::Devices), 217.0);
        assert_eq!(loaded.bottom_tab, BottomTab::Devices);
        assert_eq!(loaded.theme, rizzdaw_rune::design::Direction::Technical);
        assert_eq!(loaded.accent, Some(rizzdaw_rune::design::Accent::Violet));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn legacy_shared_bottom_height_seeds_each_tab_once() -> anyhow::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("rune-layout-migration-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("layout.json"), r#"{"bottom_height":251.0}"#)?;
        let loaded = Layout::load(&dir);
        for tab in BottomTab::ALL {
            assert_eq!(
                loaded.bottom_tab_height(tab),
                251.0,
                "legacy shared height seeds {}",
                tab.name()
            );
        }
        assert_eq!(loaded.theme, rizzdaw_rune::design::Direction::Precision);
        assert_eq!(loaded.accent, None);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn bottom_height_memory_is_per_tab() {
        let mut layout = Layout::default();
        layout.set_bottom_tab_height(BottomTab::Editor, 420.0);
        layout.set_bottom_tab_height(BottomTab::Mixer, 210.0);
        layout.bottom_tab = BottomTab::Editor;
        assert_eq!(layout.bottom_height(1.0, 1000.0), 420.0);
        layout.bottom_tab = BottomTab::Mixer;
        assert_eq!(layout.bottom_height(1.0, 1000.0), 210.0);
        layout.bottom_tab = BottomTab::Devices;
        assert_eq!(
            layout.bottom_height(1.0, 1000.0),
            300.0,
            "untouched tabs keep their own/default height rather than following the editor"
        );
    }

    #[test]
    fn float_marks_state_and_close_redocks() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        rt.click("bottom-tab-mixer");
        rt.frame(0.016);
        assert!(!rt.state.layout.float_mixer);
        rt.click("bottom-float");
        rt.frame(0.016);
        assert!(
            rt.state.layout.float_mixer,
            "floating marks the panel detached"
        );
        // While floated the docked slot shows the redock placeholder, not the mixer.
        assert!(rt.find("mix-volume-master").is_none());
        // The window-close path redocks (through a handler so the dirty
        // marking matches the real event loop).
        rt.update(|s, _| s.layout.float_mixer = false);
        rt.frame(0.016);
        assert!(rt.find("mix-volume-master").is_some());
        Ok(())
    }

    #[test]
    fn ctrl_shift_digit_floats_and_redocks_the_panel() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.on_key = Some(crate::studio_key);
        rt.frame(0.0);
        // Ctrl+Shift+2 detaches the mixer. On a US layout the shifted digit
        // types '@', so the logical key is Command('@') — the handler must
        // recognize the chord by its physical key, exactly as a native host
        // delivers it.
        let event = rune::KeyEvent {
            key: rune::Key::Command('@'),
            mods: rune::Mods {
                shift: true,
                cmd: true,
                ..Default::default()
            },
        };
        rt.key_with(event.clone(), rune::PhysicalKeyCode::Digit2, Some('2'));
        rt.key_up(event);
        rt.frame(0.016);
        assert!(rt.state.layout.float_mixer, "Ctrl+Shift+2 floats the mixer");
        assert!(rt.state.float_handles.contains_key("float-mixer"));
        // The same shortcut again closes the float (re-dock via on_close).
        rt.update(|s, tx| crate::float::toggle_float(s, crate::float::Panel::Mixer, tx));
        rt.frame(0.016);
        Ok(())
    }

    #[test]
    fn two_panels_float_without_recursing() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.on_key = Some(crate::studio_key);
        rt.frame(0.0);
        // Regression harness for the native two-float stack overflow: opening
        // a second shared window must not re-enter view evaluation unboundedly.
        rt.update(|s, tx| crate::float::float(s, crate::float::Panel::Mixer, tx));
        rt.frame(0.016);
        rt.frame(0.032);
        rt.update(|s, tx| crate::float::float(s, crate::float::Panel::Browser, tx));
        rt.frame(0.048);
        rt.frame(0.064);
        assert!(rt.state.layout.float_mixer && rt.state.layout.float_browser);
        assert!(rt.state.float_handles.contains_key("float-mixer"));
        assert!(rt.state.float_handles.contains_key("float-browser"));
        Ok(())
    }

    fn full_studio_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = crate::Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            crate::view,
            (1280., 720.),
            rune::Env::new(true, 1.),
        ))
    }

    #[test]
    fn first_mount_lands_zones_and_bottom_content_without_motion() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.frame(0.0);
        for key in ["arrangement", "bottom-slot", "inspector"] {
            let (rect, opacity) = rt
                .presented(key)
                .unwrap_or_else(|| panic!("{key} is mounted on the first frame"));
            assert_eq!(
                opacity, 1.0,
                "{key} must not fade in on the application's first mount"
            );
            let target = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .map(|e| e.target)
                .unwrap_or(rect);
            assert_eq!(
                rect, target,
                "{key} must start at its final layout frame, not spring from an origin"
            );
        }
        Ok(())
    }

    #[test]
    fn narrow_footer_lanes_do_not_overlap() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut rt = Runtime::new(
            Studio::new(Score::load(&path, true)?),
            crate::view,
            (700., 620.),
            Env::new(true, 1.),
        );
        rt.frame(0.0);
        let elements = rt.elements();
        let message = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("footer-message"))
            .expect("footer message");
        let status = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("footer-status"))
            .expect("compact footer status");
        assert!(
            message.rect[2] <= status.rect[0] + 0.5,
            "message {:?} overlaps status {:?}",
            message.rect,
            status.rect
        );
        assert_eq!(status.text.as_deref(), Some("Output off"));

        let mut narrow = Runtime::new(
            Studio::new(Score::load(&path, true)?),
            crate::view,
            (380., 620.),
            Env::new(true, 1.),
        );
        narrow.frame(0.0);
        assert!(narrow.find("footer-message").is_some());
        assert!(
            narrow.find("footer-status").is_none(),
            "the status lane drops away before it can overlap the message"
        );
        Ok(())
    }

    #[test]
    fn bottom_chrome_tooltip_rests_then_dismisses() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.frame(0.0);
        let (x, y) = rt.find("bottom-float").expect("float button is mounted");
        rt.pointer_move(x, y);
        rt.frame(0.2);
        assert!(
            rt.help_tooltip().is_none(),
            "tooltip does not appear before the rest delay"
        );
        rt.frame(0.7);
        assert_eq!(
            rt.help_tooltip().map(|(text, _)| text),
            Some("Detach this panel into its own window Ctrl Shift 4")
        );
        rt.pointer_move(x + 180.0, y);
        rt.frame(0.016);
        assert!(
            rt.help_tooltip().is_none(),
            "leaving the control dismisses it"
        );
        Ok(())
    }

    #[test]
    fn bottom_close_reflows_the_arrangement_on_the_zone_spring() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.frame(0.0);
        let start = rt
            .presented("arrangement")
            .expect("arrangement is mounted")
            .0[3];
        rt.click("bottom-close");
        // Let the spring advance, but not finish: the arrangement should be
        // visibly between its open-slot and closed-slot heights.
        rt.frame(0.08);
        let middle = rt
            .presented("arrangement")
            .expect("arrangement remains mounted")
            .0[3];
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let end = rt
            .presented("arrangement")
            .expect("arrangement remains mounted")
            .0[3];
        assert!(
            middle > start + 1.0,
            "closing the slot starts a visible reflow: start {start}, middle {middle}"
        );
        assert!(
            middle < end - 1.0,
            "the reflow is eased over frames rather than instant: middle {middle}, end {end}"
        );
        Ok(())
    }

    #[test]
    fn bottom_tab_content_mount_transitions_are_animated_after_input() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.frame(0.0);
        rt.click("bottom-tab-mixer");
        let (_, entering) = rt
            .presented("mix-panel")
            .expect("mixer content mounted after its tab click");
        assert!(
            entering < 0.999,
            "mixer content should still be entering one frame after the click; opacity {entering}"
        );
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let (_, settled) = rt
            .presented("mix-panel")
            .expect("mixer content remains mounted");
        assert_eq!(settled, 1.0);

        rt.click("bottom-tab-devices");
        let (_, entering) = rt
            .presented("fx-rack")
            .expect("device content mounted after its tab click");
        assert!(
            entering < 0.999,
            "device content should still be entering one frame after the click; opacity {entering}"
        );
        Ok(())
    }

    fn presented_bottom_height(rt: &mut Runtime<Studio>) -> f32 {
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("bottom-slot"))
            .map(|e| e.rect[3])
            .unwrap_or(0.0)
    }

    fn compact_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut song = Score::load(&path, true)?;
        song.ctl.add_track("Fifth")?;
        song.ctl.add_track("Sixth")?;
        song.reindex();
        let mut rt = Runtime::new(
            Studio::new(song),
            crate::view,
            (1024., 576.),
            Env::new(true, 1.),
        );
        rt.window_focus(true);
        rt.frame(0.);
        Ok(rt)
    }

    #[test]
    fn responsive_dock_titles_fit_and_editor_focus_follows_the_row() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        for size in [(1024., 576.), (1440., 900.)] {
            let mut s = Studio::new(Score::load(&path, true)?);
            let track = s.song.doc().tracks()[s.track].id();
            let clip = s.selected().expect("audio clip").id();
            let track_name = "Wide string section · ".repeat(4);
            let clip_name = "Long held notes from the last chorus · ".repeat(3);
            s.song.ctl.rename_track(track, track_name.trim())?;
            s.song.ctl.rename_clip(clip, clip_name.trim())?;
            s.song.reindex();
            let mut rt = Runtime::new(s, crate::view, size, Env::new(true, 1.));
            rt.on_key = Some(crate::studio_key);
            rt.window_focus(true);
            rt.frame(0.);
            let [left, top, width, _] = rt.presented("bottom-slot").unwrap().0;
            let body = rt.presented("inspector").unwrap().0;
            let mut right = left;
            for id in [
                "bottom-tab-editor",
                "bottom-tab-mixer",
                "bottom-tab-devices",
                "bottom-track-title",
                "bottom-clip-title",
                "bottom-zoom",
                #[cfg(feature = "workspace-experimental")]
                "workspace-compose",
                "bottom-float",
                "bottom-close",
            ] {
                let [x, y, w, h] = rt
                    .presented(id)
                    .unwrap_or_else(|| panic!("{size:?}: {id}"))
                    .0;
                assert!(
                    x >= right && w > 0. && x + w <= left + width,
                    "{size:?}: {id}"
                );
                assert!(y >= top && h > 0. && y + h <= body[1], "{size:?}: {id}");
                right = x + w;
            }
            rt.update(|_, tx| tx.focus("bottom-tabs", true));
            rt.frame(0.016);
            key(&mut rt, rune::Key::Right);
            assert_eq!(rt.state.bottom_tab_cursor, Some(BottomTab::Mixer));
            assert_eq!(rt.state.layout.bottom_tab, BottomTab::Editor);
            assert_eq!(rt.presented_focus_key(), Some("bottom-tabs"));
            for stop in [
                "bottom-zoom",
                #[cfg(feature = "workspace-experimental")]
                "workspace-compose",
                "bottom-float",
                "bottom-close",
            ] {
                key(&mut rt, rune::Key::Tab);
                assert_eq!(rt.presented_focus_key(), Some(stop), "{size:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn compact_editor_keeps_four_lanes_clear_and_inspector_operable() -> anyhow::Result<()> {
        let mut rt = compact_runtime()?;
        assert_eq!(rt.state.visible_rows.get(), 4);
        let splitter_top = rt.presented("resize-bottom").unwrap().0[1];
        for track in &rt.state.song.doc().tracks()[..4] {
            let [_, y, _, h] = rt.presented(&format!("lane-{}", track.id())).unwrap().0;
            assert!(h >= 38. && y + h <= splitter_top);
        }
        let [_, top, _, height] = rt.presented("inspector").unwrap().0;
        assert_eq!(height, 168.);
        for control in ["inspector-name", "gain", "volume"] {
            let [_, y, _, h] = rt.presented(control).unwrap().0;
            assert!(y >= top && y + h <= top + height, "{control}");
        }

        rt.update(|_, tx| tx.focus("resize-bottom", true));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Right);
        assert_eq!(rt.state.layout.bottom_height_editor, 216.);
        key(&mut rt, rune::Key::Right);
        assert_eq!(presented_bottom_height(&mut rt), 228.);
        assert!(rt.find("inspector-fade-in").is_some());
        assert_eq!(focused_key(&rt).as_deref(), Some("resize-bottom"));
        Ok(())
    }

    #[test]
    fn compact_drag_previews_from_the_visible_split_and_cancels_cleanly() -> anyhow::Result<()> {
        let mut rt = compact_runtime()?;
        let (x, y) = rt.find("resize-bottom").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 20.);
        rt.frame(0.016);
        assert_eq!(rt.presented("bottom-slot").unwrap().0[3], 224.);
        assert_eq!(rt.state.layout.bottom_height_editor, 300.);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(presented_bottom_height(&mut rt), 204.);
        assert_eq!(rt.state.layout.bottom_height(1., 535.), 300.);

        let x = x + 40.;
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 30.);
        rt.frame(0.016);
        rt.pointer_up(x, y - 30.);
        rt.frame(0.016);
        assert_eq!(rt.state.layout.bottom_height_editor, 234.);
        rt.update(|s, _| s.layout.float_editor = true);
        rt.frame(0.016);
        assert!(rt.find("inspector").is_none());
        rt.update(|s, _| s.layout.float_editor = false);
        rt.frame(0.016);
        assert_eq!(presented_bottom_height(&mut rt), 234.);
        assert!(rt.find("inspector").is_some());
        Ok(())
    }

    #[test]
    fn bottom_slot_restores_each_tabs_height_in_the_full_window() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.update(|s, _| {
            s.layout.set_bottom_tab_height(BottomTab::Editor, 340.0);
            s.layout.set_bottom_tab_height(BottomTab::Mixer, 210.0);
            s.layout.set_bottom_tab_height(BottomTab::Devices, 260.0);
        });
        rt.frame(0.0);
        assert!(
            (presented_bottom_height(&mut rt) - 340.0).abs() < 1.0,
            "editor starts at its own height"
        );
        rt.click("bottom-tab-mixer");
        assert!(
            (presented_bottom_height(&mut rt) - 210.0).abs() < 1.0,
            "switching to the mixer restores the mixer height"
        );
        rt.click("bottom-tab-devices");
        assert!(
            (presented_bottom_height(&mut rt) - 260.0).abs() < 1.0,
            "switching to devices restores the devices height"
        );
        rt.click("bottom-tab-editor");
        assert!(
            (presented_bottom_height(&mut rt) - 340.0).abs() < 1.0,
            "switching back restores the editor height"
        );
        Ok(())
    }

    #[test]
    fn splitter_hover_uses_the_smooth_studio_tween() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.frame(0.0);
        let (x, y) = rt
            .find("resize-bottom")
            .expect("bottom splitter is visible while the slot is open");
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        let hover = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("resize-bottom"))
            .map(|e| e.hover)
            .unwrap_or(0.0);
        assert!(
            hover > 0.001 && hover < 0.999,
            "one frame into hover the highlight should be tweening, not instant; hover={hover}"
        );
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        rt.pointer_move(x, y - 30.0);
        rt.frame(1.0 / 60.0);
        let hover = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("resize-bottom"))
            .map(|e| e.hover)
            .unwrap_or(0.0);
        assert!(
            hover > 0.001 && hover < 0.999,
            "one frame after hover ends the highlight should ease out, not cut; hover={hover}"
        );
        Ok(())
    }

    #[test]
    fn splitter_drag_updates_only_the_active_tabs_height() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.update(|s, _| {
            s.layout.set_bottom_tab_height(BottomTab::Editor, 300.0);
            s.layout.set_bottom_tab_height(BottomTab::Mixer, 210.0);
            s.layout.set_bottom_tab_height(BottomTab::Devices, 260.0);
        });
        rt.frame(0.0);
        rt.click("bottom-tab-mixer");
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let (x, y) = rt
            .find("resize-bottom")
            .expect("bottom splitter is visible while the slot is open");
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 48.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x, y - 48.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.layout.bottom_tab_height(BottomTab::Mixer), 258.0);
        assert_eq!(
            rt.state.layout.bottom_tab_height(BottomTab::Editor),
            300.0,
            "the inactive editor height is untouched"
        );
        assert_eq!(rt.state.layout.bottom_tab_height(BottomTab::Devices), 260.0);
        Ok(())
    }

    #[test]
    fn playhead_follow_pages_the_arrangement() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.frame(0.0);
        rt.update(|s, tx| {
            let (left, ppt, width) = s.viewport.get();
            assert!(ppt > 0. && width > 0., "arrangement viewport is live");
            let span = width / ppt;
            // Park the playhead two viewport-widths past the right edge.
            s.position = (left + span * 2.5) as i64;
            s.follow_tick(tx);
        });
        // The viewport tuple refreshes when the arrangement next renders —
        // assert on the scroll state directly, then verify the re-rendered
        // viewport agrees.
        let (_, ppt, width) = rt.state.viewport.get();
        let span = width / ppt;
        let pos = rt.state.position as f32;
        let left = rt.state.left;
        assert!(
            pos >= left && pos < left + span,
            "follow re-anchored the scroll so the playhead is visible: pos={pos} window=[{left}, {})",
            left + span
        );
        // And it must sit near the left edge (the 12% anchor), not the right.
        assert!(pos - left < span * 0.5);
        rt.frame(0.016);
        let (rendered_left, ..) = rt.state.viewport.get();
        assert_eq!(rendered_left, rt.state.left);
        Ok(())
    }

    #[test]
    fn playhead_follow_leaves_in_view_playback_alone() -> anyhow::Result<()> {
        let mut rt = full_studio_runtime()?;
        rt.frame(0.0);
        rt.update(|s, tx| {
            let (left, ppt, width) = s.viewport.get();
            let span = width / ppt;
            s.position = (left + span * 0.5) as i64;
            let before = s.left;
            s.follow_tick(tx);
            assert_eq!(s.left, before, "visible playhead never moves the scroll");
        });
        Ok(())
    }
    fn key(rt: &mut Runtime<Studio>, k: rune::Key) {
        let event = rune::KeyEvent::from(k);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn focused_key(rt: &Runtime<Studio>) -> Option<String> {
        let tree = rt.accessibility_tree();
        tree.nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .and_then(|(_, node)| node.author_id().map(str::to_owned))
    }

    #[test]
    fn devices_actions_share_one_stop_and_leave_close_reachable() -> anyhow::Result<()> {
        use rune::Key;
        let mut rt = studio_runtime()?;
        rt.on_key = Some(crate::studio_key);
        rt.frame(0.);
        rt.click("bottom-tab-devices");
        rt.frame(0.016);
        rt.update(|_, tx| tx.focus("bottom-tabs", true));
        rt.frame(0.016);
        let check_action = |rt: &Runtime<Studio>, key: &str| {
            assert_eq!(focused_key(rt).as_deref(), Some("bottom-actions"));
            let tree = rt.accessibility_tree();
            let (_, bar) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
            assert!(tree.nodes.iter().any(|(id, n)| {
                Some(*id) == bar.active_descendant() && n.author_id() == Some(key)
            }));
        };
        key(&mut rt, Key::Tab);
        check_action(&rt, "bottom-zoom");
        key(&mut rt, Key::Right);
        check_action(&rt, "bottom-float");
        assert!(!rt.state.layout.float_devices);
        key(&mut rt, Key::Tab);
        assert_eq!(focused_key(&rt).as_deref(), Some("bottom-close"));
        let mut back = rune::KeyEvent::from(Key::Tab);
        back.mods.shift = true;
        rt.key(back.clone());
        rt.key_up(back);
        rt.frame(0.016);
        check_action(&rt, "bottom-float");
        key(&mut rt, Key::Enter);
        assert!(rt.state.layout.float_devices);
        assert!(rt.state.float_handles.contains_key("float-devices"));
        rt.update(|_, tx| tx.focus("bottom-actions", true));
        rt.frame(0.016);
        key(&mut rt, Key::Left);
        check_action(&rt, "bottom-zoom");
        key(&mut rt, Key::Enter);
        assert!(matches!(rt.state.page, Page::Devices));
        Ok(())
    }

    #[test]
    fn bottom_tabs_are_one_composite_keyboard_stop() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        // The strip is the single keyboard stop; no individual tab is focusable.
        let focusable = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .filter(|e| {
                    e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("bottom-tab-") && k != "bottom-tab-height")
                        && e.focusable
                })
                .count()
        };
        assert_eq!(
            focusable(&rt),
            0,
            "individual tabs are never keyboard stops"
        );
        assert!(
            rt.elements()
                .into_iter()
                .any(|e| e.key.as_deref() == Some("bottom-tabs") && e.focusable),
            "the strip composite is the one stop"
        );
        // All three stay present by name.
        for key in [
            "bottom-tab-editor",
            "bottom-tab-mixer",
            "bottom-tab-devices",
        ] {
            assert!(rt.find(key).is_some(), "{key} remains named in the tree");
        }
        // Roving moves the cursor without activating; focus stays on the strip.
        rt.update(|_, tx| tx.focus("bottom-tabs", true));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("bottom-tabs"));
        key(&mut rt, rune::Key::Right);
        assert_eq!(
            rt.state.bottom_tab_cursor,
            Some(BottomTab::Mixer),
            "Right roves the cursor"
        );
        assert_eq!(
            rt.state.layout.bottom_tab,
            BottomTab::Editor,
            "roving does not activate"
        );
        assert_eq!(
            focused_key(&rt).as_deref(),
            Some("bottom-tabs"),
            "focus never leaves the composite"
        );
        // Enter activates the cursor tab.
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.layout.bottom_tab, BottomTab::Mixer);
        // Roving wraps around the ends: mixer → devices → editor.
        key(&mut rt, rune::Key::Right);
        key(&mut rt, rune::Key::Right);
        assert_eq!(
            rt.state.bottom_tab_cursor,
            Some(BottomTab::Editor),
            "cursor wraps circularly past the last tab"
        );
        // Clicking a tab activates it directly and re-anchors the cursor.
        rt.click("bottom-tab-devices");
        rt.frame(0.016);
        assert_eq!(rt.state.layout.bottom_tab, BottomTab::Devices);
        assert_eq!(
            rt.state.bottom_tab_cursor, None,
            "click re-anchors the cursor"
        );
        Ok(())
    }
}
