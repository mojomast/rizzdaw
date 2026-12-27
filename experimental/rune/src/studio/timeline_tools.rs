//! Arrangement's contextual actions share the existing document and lower splitter.
use super::{
    Page, Palette, Studio, browser,
    layout::BottomTab,
    record, sampler,
    time_selection::{Projection, Span},
};
use rune::{El, el};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Sounds,
    Sampler,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) review: Option<crate::recent_actions::Review>,
    tool: Option<Tool>,
    pub(super) recording: bool,
    selection: Option<Span>,
    dragging: Option<Span>,
    previous_zoom: Option<(usize, f32)>,
    navigation: Option<&'static str>,
    tools: Option<&'static str>,
    channel: Option<(rizz_core::TrackId, &'static str)>,
}

pub(super) fn dock_focus(s: &Studio) -> bool {
    s.page == Page::Arrange && s.forge_docked() && crate::forge::editing(s)
}

/// While editing a patch in Arrange, each surrounding control row gets one
/// Tab stop. Move actual focus so Enter and slider keys use the same handlers
/// as in the undocked view. Omit unavailable controls from the arrow cycle.
#[derive(Clone, Copy)]
pub(super) enum DockRow {
    Navigation,
    Tools,
    Channel(rizz_core::TrackId),
}

impl DockRow {
    pub(super) fn mount(
        self,
        s: &Studio,
        mut parent: El,
        items: Vec<(&'static str, bool, El)>,
    ) -> El {
        let current = match self {
            Self::Navigation => s.timeline.navigation,
            Self::Tools => s.timeline.tools,
            Self::Channel(id) => s
                .timeline
                .channel
                .filter(|(track, _)| *track == id)
                .map(|(_, key)| key),
        };
        let enabled: Vec<_> = if dock_focus(s) {
            items
                .iter()
                .filter(|(_, live, _)| *live)
                .map(|(key, _, _)| *key)
                .collect()
        } else {
            Vec::new()
        };
        let selected = current
            .filter(|key| enabled.contains(key))
            .or_else(|| enabled.first().copied());
        for (key, live, mut face) in items {
            if live && let Some(i) = enabled.iter().position(|&k| k == key) {
                let prev = enabled[(i + enabled.len() - 1) % enabled.len()];
                let next = enabled[(i + 1) % enabled.len()];
                face = face.focusable(selected == Some(key)).on_key_preview(
                    move |s: &mut Studio, event, tx| {
                        if event.mods != rune::Mods::NONE || !dock_focus(s) {
                            return false;
                        }
                        let dest = match event.key {
                            rune::Key::Left => prev,
                            rune::Key::Right => next,
                            _ => return false,
                        };
                        let target = match self {
                            Self::Navigation => {
                                s.timeline.navigation = Some(dest);
                                dest.to_owned()
                            }
                            Self::Tools => {
                                s.timeline.tools = Some(dest);
                                dest.to_owned()
                            }
                            Self::Channel(id) => {
                                s.timeline.channel = Some((id, dest));
                                format!("lane-{dest}-{id}")
                            }
                        };
                        tx.focus_when_shown(target, true);
                        tx.instant();
                        true
                    },
                );
            }
            parent = parent.child(face);
        }
        parent
    }
}

pub(super) fn mounted(s: &Studio) -> bool {
    s.page == Page::Arrange
        && s.timeline.tool.is_some()
        && s.layout.bottom_open
        && s.layout.bottom_tab == BottomTab::Editor
        && !s.layout.float_editor
}

pub(super) fn sampler_visible(s: &Studio) -> bool {
    mounted(s) && s.timeline.tool == Some(Tool::Sampler)
}

pub(super) fn sounds_visible(s: &Studio) -> bool {
    mounted(s) && s.timeline.tool == Some(Tool::Sounds)
}

pub(super) fn close(s: &mut Studio) {
    match s.timeline.tool.take() {
        Some(Tool::Sounds) => {
            browser::forge_sounds::stop(s);
            crate::typing::cancel(s);
        }
        Some(Tool::Sampler) => sampler::stop(s),
        None => (),
    }
}

pub(super) fn show(s: &mut Studio, tool: Tool) {
    if crate::forge::pending(s) {
        s.notice = "Apply or cancel the Forge draft first".into();
        return;
    }
    if s.page != Page::Arrange || s.layout.float_editor {
        s.notice = "Return to Arrange and dock the editor first".into();
        return;
    }
    if s.automation.active() || s.record.active() || s.performance_take.active() {
        s.notice = "Finish the current pass before switching editors".into();
        return;
    }
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::active(s) && !crate::workspace::can_leave(s) {
        return;
    }
    let collapse = mounted(s) && s.timeline.tool == Some(tool);
    close(s);
    if collapse {
        s.layout.bottom_open = false;
    } else {
        crate::typing::cancel(s);
        crate::mix::discard_exact_entries(s);
        s.timeline.tool = Some(tool);
        s.layout.bottom_open = true;
        s.layout.bottom_tab = BottomTab::Editor;
    }
    s.layout.mark();
}

pub(super) fn selection(s: &Studio) -> Option<Span> {
    s.timeline.selection
}
pub(super) fn highlight(s: &Studio) -> Option<Span> {
    s.timeline.dragging.or(selection(s))
}

pub(super) fn ruler(s: &mut Studio, d: &rune::Drag, left: f32, width: f32, ppt: f32) {
    let projection = Projection {
        left,
        width,
        pixels_per_tick: ppt,
        grid: s.drag_step(),
    };
    let span = projection.drag(d.start_x, d.x);
    match d.phase {
        rune::Phase::Down => s.timeline.dragging = None,
        rune::Phase::Move => s.timeline.dragging = span,
        rune::Phase::Up => {
            s.timeline.dragging = None;
            if d.cancelled() {
                return;
            }
            if d.dx.abs() < 4. {
                s.seek((left + d.x.clamp(0., width) / ppt).round() as i64);
            } else if let Some(range) = span {
                s.timeline.selection = Some(range);
                s.notice = format!(
                    "Selected ticks {}–{} · {} snap",
                    range.start,
                    range.end,
                    s.drag_step_name()
                );
            } else {
                s.notice = "Drag across at least one grid interval".into();
            }
        }
    }
}

fn range(s: &Studio) -> Option<Span> {
    selection(s).or_else(|| {
        s.selected()
            .and_then(|c| Span::new(c.start().get(), c.end().get()))
    })
}

pub(super) fn loop_range(s: &mut Studio) {
    if crate::forge::pending(s) {
        s.notice = "Apply or cancel the Forge draft first".into();
    } else if s.record.active() || s.performance_take.active() || s.automation.active() {
        s.notice = "Finish the current pass before changing the loop".into();
    } else if let Some(r) = selection(s) {
        s.run(|ctl| ctl.set_loop(Some((r.start, r.end)), true));
    } else if s.selected().is_some() {
        s.apply_action("loop-clip");
    } else {
        s.notice = "Select a clip or drag across the ruler to loop a range".into();
    }
}

pub(super) fn retire_hidden(s: &mut Studio) {
    if s.timeline.tool.is_some() && !mounted(s) {
        close(s);
    }
}

fn zoom(s: &mut Studio) {
    if let Some((zoom, left)) = s.timeline.previous_zoom.take() {
        s.zoom = zoom;
        s.left = left.min(s.song.end - s.song.end / zoom as f32);
    } else if let Some(r) = range(s) {
        s.timeline.previous_zoom = Some((s.zoom, s.left));
        (s.zoom, s.left) = r.fit(s.song.end);
    } else {
        s.notice = "Select a clip or drag across the ruler first".into();
    }
}

pub(super) fn strip_height(s: &Studio, scale: f32) -> f32 {
    if s.timeline.recording || s.record.active() {
        (34. + record::INLINE_HEIGHT) * scale
    } else {
        34. * scale
    }
}

pub(super) fn start_instrument(s: &mut Studio, tx: &mut rune::Tx) {
    if s.page != Page::Arrange || s.performance_take.active() {
        return;
    }
    if !sounds_visible(s) {
        show(s, Tool::Sounds);
    }
    if !sounds_visible(s) {
        return;
    }
    crate::performance_take::record(s);
    if s.performance_take.recording() && sounds_visible(s) {
        crate::browser::forge_sounds::stop(s);
        tx.focus_when_shown("sounds-perform", true);
    }
}

pub(super) fn strip(s: &Studio, p: &Palette, w: f32) -> El {
    if s.performance_take.active() {
        return crate::performance_take::strip(s, p, w);
    }
    let u = p.scale;
    let mut row = el()
        .key("arrange-tools")
        .role("group")
        .label("Arrangement tools")
        .size(w, strip_height(s, u))
        .fill(p.panel);
    let mut x = 8.;
    let recording = s.timeline.recording || s.record.active();
    let back = s.timeline.previous_zoom.is_some();
    // Budget for the expanded Recent notes group even while it is off.
    // Standard row: 453 through Zoom, optional 101 for Clear range,
    // 114 for Record MIDI and 286 for the three Recent actions.
    let has_range = selection(s).is_some();
    let compact = w < (if has_range { 954. } else { 853. }) * u;
    let width = |full, small| if compact { small } else { full };
    let buttons: [(&str, &str, f32, bool, fn(&mut Studio)); 6] = [
        (
            "arrange-sounds",
            "Sounds",
            width(72., 58.),
            mounted(s) && s.timeline.tool == Some(Tool::Sounds),
            |s| show(s, Tool::Sounds),
        ),
        (
            "arrange-slice",
            "Slice",
            width(58., 44.),
            sampler_visible(s),
            |s| show(s, Tool::Sampler),
        ),
        (
            "arrange-input",
            "Audio in",
            width(78., 60.),
            recording,
            |s| s.timeline.recording = !s.timeline.recording,
        ),
        (
            "arrange-loop",
            "Loop selection",
            width(116., 46.),
            false,
            loop_range,
        ),
        (
            "arrange-zoom",
            if back { "Zoom back" } else { "Zoom to fit" },
            width(96., 46.),
            back,
            zoom,
        ),
        (
            "arrange-clear",
            "Clear range",
            width(96., 64.),
            false,
            |s| s.timeline.selection = None,
        ),
    ];
    let mut tools = Vec::with_capacity(buttons.len());
    for (key, title, button_w, active, action) in buttons {
        if key == "arrange-clear" && !has_range {
            continue;
        }
        let caption = match key {
            "arrange-loop" if compact => "Loop",
            "arrange-zoom" if compact && back => "Back",
            "arrange-zoom" if compact => "Fit",
            "arrange-clear" if compact => "Deselect",
            _ => title,
        };
        let mut button = p.control(key, caption, button_w, active, action);
        if caption != title {
            button = button.label(title).help(title);
        }
        tools.push((key, true, button.press_on_return().absolute(x * u, 4. * u)));
        x += button_w + width(5., 4.);
    }
    row = DockRow::Tools.mount(s, row, tools);
    let take_w = width(108., 90.);
    row = row.child(
        p.control("arrange-midi-take", "Record MIDI", take_w, false, |_| {})
            .on_press(start_instrument)
            .press_on_return()
            .absolute(x * u, 4. * u),
    );
    let gap = width(6., 4.);
    x += take_w + gap;
    let enabled = s.recent.enabled();
    let review = s.timeline.review.is_some();
    let review_w = width(90., 72.);
    let clear_w = width(62., 46.);
    let actions_w = gap + review_w + gap + clear_w;
    let room = w / u - x - 8.;
    let (recent, recent_w) = if room >= 112. + actions_w {
        ("Recent notes", 112.)
    } else {
        ("Recent", 58.)
    };
    if room >= recent_w {
        row = row.child(
            p.control("recent-enable", recent, recent_w, enabled, |s| {
                s.timeline.review = None;
                s.recent.set_enabled(!s.recent.enabled());
                s.notice = if s.recent.enabled() {
                    "Typing, Forge keys and monitored MIDI · in memory for 60s, up to 16 bars · UI timing"
                } else {
                    "Recent notes cleared and disabled"
                }
                .into();
            })
            .label("Recent notes")
            .help(if enabled {
                "Disable Recent notes and clear the captured notes"
            } else {
                "Recent notes · remember up to 16 bars of playing for 60 seconds"
            })
            .press_on_return()
            .absolute(x * u, 4. * u),
        );
        x += recent_w + gap;
        if enabled && room >= recent_w + actions_w {
            row = row.child(
                p.control(
                    "recent-review",
                    if review { "Keep MIDI" } else { "Capture" },
                    review_w,
                    review,
                    move |s| {
                        if review {
                            crate::performance_capture::State::keep(s)
                        } else {
                            crate::performance_capture::State::review(s)
                        }
                    },
                )
                .press_on_return()
                .absolute(x * u, 4. * u),
            );
            row = row.child(
                p.control("recent-clear", "Clear", clear_w, false, |s| {
                    s.timeline.review = None;
                    s.recent.clear();
                    s.notice = "Recent notes cleared".into();
                })
                .press_on_return()
                .absolute((x + review_w + gap) * u, 4. * u),
            );
            x += actions_w;
        }
    }
    if w > (x + 180.) * u {
        let label = match selection(s) {
            Some(r) => format!("Ticks {}–{} · {} snap", r.start, r.end, s.drag_step_name()),
            None => format!("Drag ruler to select · {} snap", s.drag_step_name()),
        };
        row = row.child(
            p.label(label, 11., 550., p.dim)
                .w(w - (x + 10.) * u)
                .truncate()
                .absolute(x * u, 10. * u),
        );
    }
    if recording {
        row = row.child(record::inline(s, p, w).absolute(0., 34. * u));
    }
    row
}

pub(super) fn panel(s: &Studio, p: &Palette, w: f32, h: f32) -> Option<El> {
    if !mounted(s) {
        return None;
    }
    Some(match s.timeline.tool? {
        Tool::Sounds => browser::forge_sounds::view(s, p, w, h),
        Tool::Sampler => sampler::inline_view(s, p, w, h),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizzdaw_cli::Staging;
    use rune::{AppSpec, Env, Key, KeyEvent, Pick, Runtime};
    use std::sync::Arc;

    fn toolbar(size: (f32, f32)) -> anyhow::Result<(Staging, Runtime<Studio>)> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Toolbar.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let track = song.ctl.add_live_forge_track("Ballast")?;
        song.reindex();
        let mut s = Studio::new(song);
        s.paths.local = dir.path().join("profile");
        s.ui_zoom = 1.;
        s.select_track(1);
        assert_eq!(s.song.doc().tracks()[s.track].id(), track);
        let mut rt = crate::studio_input(AppSpec::without_init("Studio", size, crate::view), s)
            .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        rt.frame(0.016);
        Ok((dir, rt))
    }

    fn press(rt: &mut Runtime<Studio>, key: Key) {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn check_actions(rt: &mut Runtime<Studio>) {
        let [left, top, width, height] = rt.presented("arrange-tools").unwrap().0;
        let mut right = left;
        for key in [
            "arrange-sounds",
            "arrange-slice",
            "arrange-input",
            "arrange-loop",
            "arrange-zoom",
            "arrange-clear",
            "arrange-midi-take",
            "recent-enable",
            "recent-review",
            "recent-clear",
        ] {
            if (key == "arrange-clear" && selection(&rt.state).is_none())
                || (matches!(key, "recent-review" | "recent-clear") && !rt.state.recent.enabled())
            {
                assert!(rt.find(key).is_none());
                continue;
            }
            let [x, y, w, h] = rt
                .presented(key)
                .unwrap_or_else(|| panic!("{key} at {width}"))
                .0;
            assert!(x >= right && x + w <= left + width, "{key} at {width}");
            assert!(y >= top && y + h <= top + height, "{key} at {height}");
            let hit = rt.element_at_with(x + w / 2., y + h / 2., Pick::new().interactive(true));
            assert_eq!(hit.expect("live action").key(), Some(key), "{width}");
            right = x + w;
        }
    }

    #[test]
    fn compact_range_keeps_record_midi_visible_and_keyboard_playable() -> anyhow::Result<()> {
        let (_dir, mut rt) = toolbar((640., 400.))?;
        let before = rt.state.song.doc().clone();
        let [x, y, w, h] = rt.presented("ruler").unwrap().0;
        rt.pointer_down(x + w * 0.25, y + h / 2.);
        rt.pointer_move(x + w * 0.75, y + h / 2.);
        rt.frame(0.016);
        rt.pointer_up(x + w * 0.75, y + h / 2.);
        rt.frame(0.016);
        assert!(selection(&rt.state).is_some());
        check_actions(&mut rt);
        rt.click("recent-enable");
        rt.frame(0.016);
        assert!(rt.state.recent.enabled());
        check_actions(&mut rt);
        rt.update(|_, tx| tx.focus("arrange-clear", true));
        rt.frame(0.016);
        press(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some("arrange-midi-take"));
        press(&mut rt, Key::Enter);
        assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);
        assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
        assert!(rt.find("arrange-midi-stop").is_some());
        assert!(rt.find("recent-enable").is_none());
        rt.click("take-cancel");
        rt.frame(0.016);
        assert!(!rt.state.performance_take.active());
        check_actions(&mut rt);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn compact_recent_toggle_keeps_its_place_and_tab_order_when_enabled() -> anyhow::Result<()> {
        let (_dir, mut rt) = toolbar((689., 640.))?;
        for (width, range) in [
            (689., false),
            (852., false),
            (853., false),
            (790., true),
            (953., true),
            (954., true),
            (1280., true),
        ] {
            rt.update(move |s, _| {
                s.timeline.selection = if range { Span::new(0, 960) } else { None };
            });
            rt.set_viewport((width, 640.), 1.5);
            rt.frame(0.016);
            // Finish the previous Capture button's exit before remounting
            // it across a breakpoint where Record MIDI takes its old space.
            rt.settle_all();
            rt.frame(0.016);
            rt.update(|_, tx| tx.focus("arrange-midi-take", true));
            rt.frame(0.016);
            press(&mut rt, Key::Tab);
            assert_eq!(rt.presented_focus_key(), Some("recent-enable"), "{width}");
            let toggle = rt.presented("recent-enable").unwrap().0;
            press(&mut rt, Key::Enter);
            assert!(rt.state.recent.enabled());
            assert_eq!(rt.presented_focus_key(), Some("recent-enable"), "{width}");
            assert_eq!(rt.presented("recent-enable").unwrap().0, toggle, "{width}");
            check_actions(&mut rt);
            press(&mut rt, Key::Tab);
            assert_eq!(rt.presented_focus_key(), Some("recent-review"));
            press(&mut rt, Key::Tab);
            assert_eq!(rt.presented_focus_key(), Some("recent-clear"));
            rt.click("recent-enable");
            rt.frame(0.016);
            assert!(!rt.state.recent.enabled());
            assert!(rt.find("recent-review").is_none());
            assert!(rt.find("recent-clear").is_none());
        }
        Ok(())
    }

    #[test]
    fn arrangement_toolbar_keeps_one_editor_and_loops_without_seeking() -> anyhow::Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let mut state = Studio::new(crate::Score::load(&path, true)?);
        let (lane, index) = state
            .song
            .doc()
            .tracks()
            .iter()
            .enumerate()
            .find_map(|(lane, t)| {
                t.clips()
                    .iter()
                    .position(|c| state.song.ctl.sampler_region(c.id()).is_ok())
                    .map(|i| (lane, i))
            })
            .expect("fixture contains playable audio");
        state.select_clip(lane, index);
        let clip = state.selected().unwrap();
        let a = clip.start().get() + clip.length().get() / 4;
        let b = clip.end().get() - clip.length().get() / 4;
        state.timeline.selection = Span::new(a, b);
        let before = state.song.doc().clone();
        let playhead = state.position;
        let mut rt = Runtime::new(state, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("arrange-slice");
        rt.frame(0.25);
        assert!(rt.find("inline-sampler-pad-0").is_some());
        assert!(rt.find("arrangement").is_some());
        rt.click("inline-sampler-pad-0");
        rt.click("arrange-sounds");
        rt.frame(0.25);
        assert!(rt.find("sounds-key-36").is_some());
        assert!(!sampler_visible(&rt.state));
        crate::bottom::select_keep_editor(&mut rt.state);
        rt.frame(0.25);
        assert!(!mounted(&rt.state));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("arrange-loop");
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().loop_range(),
            Some((rizz_core::Ticks(a), rizz_core::Ticks(b)))
        );
        assert_eq!(rt.state.position, playhead);
        assert!(rt.state.page == Page::Arrange);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }
}
