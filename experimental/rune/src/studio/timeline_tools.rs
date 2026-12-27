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

pub(super) fn strip(s: &Studio, p: &Palette, w: f32) -> El {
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
    let buttons: [(&str, &str, f32, bool, fn(&mut Studio)); 6] = [
        (
            "arrange-sounds",
            "Sounds",
            72.,
            mounted(s) && s.timeline.tool == Some(Tool::Sounds),
            |s| show(s, Tool::Sounds),
        ),
        ("arrange-slice", "Slice", 58., sampler_visible(s), |s| {
            show(s, Tool::Sampler)
        }),
        ("arrange-input", "Audio in", 78., recording, |s| {
            s.timeline.recording = !s.timeline.recording
        }),
        ("arrange-loop", "Loop selection", 116., false, loop_range),
        (
            "arrange-zoom",
            if back { "Zoom back" } else { "Zoom to fit" },
            96.,
            back,
            zoom,
        ),
        ("arrange-clear", "Clear range", 96., false, |s| {
            s.timeline.selection = None
        }),
    ];
    for (key, title, width, active, action) in buttons {
        if key == "arrange-clear" && selection(s).is_none() {
            continue;
        }
        row = row.child(
            p.control(key, title, width, active, action)
                .press_on_return()
                .absolute(x * u, 4. * u),
        );
        x += width + 5.;
    }
    let taking = s.performance_take.recording();
    let pending = s.performance_take.active();
    let tx_label = if taking {
        "Stop take"
    } else if pending {
        "Keep MIDI"
    } else {
        "Record MIDI"
    };
    let tx_x = if pending { 8. } else { x };
    if pending {
        row = el()
            .key("arrange-tools")
            .role("group")
            .label("Instrument take")
            .size(w, strip_height(s, u))
            .fill(p.panel);
        row = row.child(
            p.control(
                "take-cancel",
                "Cancel take",
                100.,
                false,
                crate::performance_take::cancel,
            )
            .press_on_return()
            .absolute(122. * u, 4. * u),
        );
        let description = if taking {
            "Recording instrument · UI timing"
        } else {
            "Review · Keep creates an editable MIDI clip"
        };
        row = row.child(
            p.label(description, 12., 650., p.accent)
                .absolute(232. * u, 10. * u),
        );
    }
    let action_key = match (taking, pending) {
        (true, _) => "arrange-midi-stop",
        (false, true) => "arrange-midi-keep",
        _ => "arrange-midi-take",
    };
    row = row.child(
        p.control(action_key, tx_label, 108., taking, |_| {})
            .preserve_focus_on_press(taking)
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                if taking != s.performance_take.recording()
                    || pending != s.performance_take.active()
                {
                    return;
                }
                if taking {
                    crate::performance_take::finish_input(s, tx);
                } else if pending {
                    crate::performance_take::keep(s);
                } else {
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
            })
            .press_on_return()
            .absolute(tx_x * u, 4. * u),
    );
    if pending {
        return row;
    }
    x += 114.;
    let enabled = s.recent.enabled();
    let review = s.timeline.review.is_some();
    let capture = if enabled { 286. } else { 122. };
    if w >= (x + capture) * u {
        row = row.child(
            p.control("recent-enable", "Recent notes", 112., enabled, |s| {
                s.timeline.review = None;
                s.recent.set_enabled(!s.recent.enabled());
                s.notice = if s.recent.enabled() {
                    "Typing, Forge keys and monitored MIDI · in memory for 60s, up to 16 bars · UI timing"
                } else {
                    "Recent notes cleared and disabled"
                }
                .into();
            })
            .press_on_return()
            .absolute(x * u, 4. * u),
        );
        x += 118.;
        if enabled {
            row = row.child(
                p.control(
                    "recent-review",
                    if review { "Keep MIDI" } else { "Capture" },
                    90.,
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
                p.control("recent-clear", "Clear", 62., false, |s| {
                    s.timeline.review = None;
                    s.recent.clear();
                    s.notice = "Recent notes cleared".into();
                })
                .press_on_return()
                .absolute((x + 96.) * u, 4. * u),
            );
            x += 164.;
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
    use rune::{Env, Runtime};
    use std::sync::Arc;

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
