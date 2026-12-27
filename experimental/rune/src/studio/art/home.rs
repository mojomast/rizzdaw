//! Arrangement entry points. Every command goes through its existing owner.
use super::{Palette, Studio, Track};
use crate::{Page, commands, record, timeline_tools, tracks};
use rune::{Color, El, LineCap::Round, Shape, Tx, canvas, col, el, row};

// Older projects commonly use the same initial turquoise on every lane.
// Display a sequence for that default only. Never recolour saved material.
pub(crate) fn lane_colour(track: &Track, index: usize) -> Color {
    const INKS: [u32; 8] = [
        0x54c4b4, 0xb79bfa, 0xf3ac70, 0x7daef8, 0xe284ab, 0x85d18f, 0xe4cf76, 0x79d0e8,
    ];
    if track.color() == AUTO_COLOUR {
        Color::srgb(INKS[index % INKS.len()])
    } else {
        super::tint(track)
    }
}

pub(crate) const AUTO_COLOUR: rizz_core::Rgb = rizz_core::Rgb::new(84, 196, 180);

#[derive(Clone, Copy, Default)]
pub(crate) enum LaneHeight {
    #[default]
    Auto,
    Tall,
    Compact,
}

impl LaneHeight {
    pub(super) fn points(self, available: f32, tracks: usize, u: f32) -> f32 {
        match self {
            Self::Auto => (available / tracks.max(1) as f32).clamp(38. * u, 100. * u),
            Self::Tall => (82. * u).min(available.max(38. * u)),
            Self::Compact => 38. * u,
        }
    }

    pub(super) fn button(self, p: &Palette) -> El {
        let (label, next) = match self {
            Self::Auto => ("Height: Auto", Self::Tall),
            Self::Tall => ("Height: Tall", Self::Compact),
            Self::Compact => ("Height: Compact", Self::Auto),
        };
        p.control("lane-height", label, 128., false, |_| {})
            .help("Cycle Auto, Tall or Compact. Tall shows pan when space permits.")
            .press_on_return()
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                s.lane_height = next;
                s.first = s.track;
                tx.instant();
            })
    }
}

fn record_target(s: &Studio) -> Option<rizz_core::TrackId> {
    s.song.doc().tracks().get(s.track).map(|t| t.id())
}

impl Palette {
    // Keep the warning inside the existing Settings target.
    pub(super) fn offline_speaker(&self, ink: Color) -> El {
        let speaker = rune::Shape::new()
            .stroke_with(
                [[1., 5.], [3., 5.], [6., 2.], [6., 12.], [3., 9.], [1., 9.]],
                true,
                1.4,
                rune::LineCap::Round,
                ink,
            )
            .stroke([[9., 5.], [13., 9.]], 1.5, ink)
            .stroke([[13., 5.], [9., 9.]], 1.5, ink);
        rune::canvas(speaker.view_box(14., 14.))
            .key("transport-offline")
            .size(14. * self.scale, 14. * self.scale)
            .a11y_hidden()
    }

    pub(super) fn record_button(&self, s: &Studio) -> El {
        let session = s.session_id;
        let target = record_target(s);
        let taking = s.performance_take.recording();
        let live = taking || s.record.capturing();
        let instrument = s.page == Page::Arrange
            && !s.record.active()
            && s.song.doc().tracks().get(s.track).is_some_and(|t| {
                t.native_instrument().is_some_and(|slot| slot.enabled)
                    && rizzdaw_rune::controller::forge::live_midi(t)
            });
        let name = if taking {
            "Stop instrument take"
        } else if s.performance_take.active() {
            "Review instrument take"
        } else if instrument {
            "Record MIDI on the selected instrument"
        } else {
            "Audio recording and input settings"
        };
        self.transport_button("transport-record", name, "record", live, |_| {})
            .preserve_focus_on_press(taking)
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if session != s.session_id || taking != s.performance_take.recording() {
                    return;
                }
                if taking {
                    crate::performance_take::stop_for_review(s, tx);
                } else if s.performance_take.active() {
                    s.switch(Page::Arrange);
                    tx.focus_when_shown("arrange-midi-keep", true);
                } else if target == record_target(s) {
                    if instrument {
                        timeline_tools::start_instrument(s, tx);
                    } else if s.page == Page::Arrange {
                        s.timeline.recording = true;
                    } else {
                        record::open_here(s);
                    }
                }
            })
    }

    pub(super) fn channel_switches(
        &self,
        controls: &mut Vec<(&'static str, bool, El)>,
        s: &Studio,
        t: &Track,
        [x, y, height]: [f32; 3],
    ) {
        let u = self.scale;
        let id = t.id();
        let session = s.session_id;
        let revision = s.song.ctl.document_revision();
        use rizzdaw_rune::controller::record::Phase;
        let capture = s.record.lane_state();
        let owner = s.record.take_owner() == Some(id);
        let armed = owner && capture.0 == Phase::Armed;
        let (action, face) = match capture.0 {
            Phase::Idle if s.null || s.lost => ("Set up audio input", "R"),
            Phase::Idle => ("Arm audio", "R"),
            _ if !owner => ("Another track owns the audio take", "R"),
            Phase::Armed => ("Disarm audio", "R"),
            Phase::Opening => ("Opening audio input", "…"),
            Phase::Recording => ("Recording audio", "REC"),
            Phase::Finalizing => ("Finishing audio take", "…"),
            Phase::Ready => ("Audio take ready for review", "OK"),
            Phase::Unimportable => ("Audio take needs recovery", "!"),
        };
        let unavailable = s.performance_take.active()
            || s.midiin.active()
            || s.automation.active()
            || crate::forge::pending(s);
        let can_arm = armed || (capture.0 == Phase::Idle && !unavailable);
        for (index, (name, letter, active, ink)) in [
            ("Mute", "M", t.mute(), self.tokens.warning),
            ("Solo", "S", t.solo(), self.accent),
            (action, "R", armed, self.record_ink()),
        ]
        .into_iter()
        .enumerate()
        {
            if index == 2 && s.page != Page::Arrange {
                continue;
            }
            let label = format!("{name} · {}", t.name());
            let recording = index == 2 && owner && capture.0 == Phase::Recording;
            let disabled = if index == 2 {
                !can_arm
            } else {
                unavailable || s.record.active()
            };
            let lit = active || recording;
            let mut button = el()
                .key(format!("lane-{letter}-{id}"))
                .size(24. * u, height)
                .absolute(x + index as f32 * 26. * u, y)
                .role("switch")
                .checked(active)
                .label(label.clone())
                .help(label)
                .disabled(disabled)
                .focusable(!disabled)
                .press_on_return()
                .focus_ring(2., -2., self.ink)
                .center()
                .radius(4. * u)
                .border(1., if lit { ink } else { self.grid })
                .fill(if lit { ink } else { self.tokens.raised })
                .hover_fill(if lit {
                    ink.mix(self.ink, 0.15)
                } else {
                    self.control_hover()
                })
                .child(self.label(
                    if index == 2 { face } else { letter },
                    if recording { 9. } else { 12. },
                    720.,
                    if lit {
                        self.bg
                    } else if disabled {
                        self.dim
                    } else {
                        self.ink
                    },
                ))
                .on_press(move |s: &mut Studio, _: &mut Tx| {
                    if disabled
                        || session != s.session_id
                        || revision != s.song.ctl.document_revision()
                        || crate::mix::busy(s)
                        || s.song.ctl.undo_stack().in_gesture()
                    {
                        return;
                    }
                    if index == 2 {
                        if capture == s.record.lane_state()
                            && owner == (s.record.take_owner() == Some(id))
                        {
                            record::lane_arm(s, id);
                        }
                    } else if s.performance_take.active()
                        || s.record.active()
                        || s.midiin.active()
                        || s.automation.active()
                        || crate::forge::pending(s)
                    {
                        s.notice = "Finish the take or draft before editing the mix".into();
                    } else if index == 0 {
                        s.run(|ctl| ctl.set_mute(id, !active));
                    } else {
                        s.run(|ctl| ctl.set_solo(id, !active));
                    }
                });
            // Keep the latched state readable without distinguishing hues.
            if lit {
                button = button.child(
                    el().size(10. * u, 2. * u)
                        .absolute(7. * u, height - 3. * u)
                        .radius(u)
                        .fill(self.bg)
                        .a11y_hidden(),
                );
            }
            controls.push((letter, !disabled, button));
        }
    }

    pub(super) fn first_sound(&self, s: &Studio, panel: El, w: f32, h: f32) -> El {
        let u = self.scale;
        let tall = h >= 208. * u;
        let detailed = h >= 154. * u;
        let mut body = col()
            .size(w, h)
            .center()
            .gap(if tall { 20. } else { 10. } * u);
        if h >= 104. * u {
            let mut heading = col().center().gap(3. * u).child(
                self.label(
                    "Start your song",
                    if tall { 26. } else { 21. },
                    730.,
                    self.ink,
                )
                .key("start-title")
                .max_w(w)
                .truncate(),
            );
            if detailed && w >= 300. * u && (s.null || s.lost) {
                let ink = if s.lost {
                    self.tokens.danger
                } else {
                    self.tokens.warning
                };
                let action = if s.lost {
                    "Output lost · Restore audio"
                } else {
                    "Set up audio to hear your song"
                };
                heading = heading.child(
                    self.control("start-audio", action, 248., true, |s| {
                        if s.page == Page::Arrange
                            && !s.performance_take.active()
                            && !s.record.active()
                        {
                            s.switch(Page::Settings);
                        }
                    })
                    .size(248. * u, 24. * u)
                    .press_on_return()
                    .border(1., ink)
                    .help(
                        "Open audio settings to choose an output. You can keep editing in silence.",
                    ),
                );
            } else if detailed && w >= 440. * u {
                heading = heading.child(self.label(
                    "Pick a sound, build a beat or drop audio onto the timeline.",
                    if tall { 14. } else { 12.5 },
                    500.,
                    self.dim,
                ));
            }
            body = body.child(heading);
        }

        // The floating editor can be narrower than the main window. Shorten
        // captions before sacrificing a command or changing the Tab order.
        let actions = [
            ("sound", "Add sound", "Sound", "Browse presets"),
            ("drums", "Add drums", "Drums", "Build a beat"),
            ("import", "Import audio", "Import", "WAV, FLAC, MP3"),
            ("record", "Record audio", "Record", "Choose an input"),
            ("demo", "Open demo", "Demo", "Explore a song"),
        ];
        let gap = (w / 72.).min(12. * u);
        let count = actions.len() as f32;
        let width = ((w - (count + 3.) * gap) / count).min(208. * u);
        let height = if tall {
            112.
        } else if detailed {
            88.
        } else {
            60.
        };
        let height = (height * u).min((h - 8. * u).max(1.));
        let short = width < 112. * u;
        let icon_only = width < 56. * u;
        let mut choices = row().center().gap(gap).role("group").label("Song starters");
        for (key, name, compact, description) in actions {
            let primary = key == "sound" && !(s.null || s.lost);
            let look = self.button_look(primary, true, None);
            let mut action = col()
                .key(format!("start-{key}"))
                .size(width, height)
                .center()
                .gap(if tall { 6. } else { 3. } * u)
                .radius(self.tokens.panel_radius.min(10.) * u)
                .role("button")
                .label(name)
                .help(if short { name } else { description })
                .press_on_return()
                .fill(look.fill)
                .border(1., look.border)
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if s.page != Page::Arrange || s.performance_take.active() || s.record.active() {
                        return;
                    }
                    match key {
                        "sound" => timeline_tools::show(s, timeline_tools::Tool::Sounds),
                        "drums" => commands::add_track(s, tx, tracks::Create::Drums),
                        "import" => crate::session::import_dialog(s, tx),
                        "record" => s.timeline.recording = true,
                        _ => match crate::welcome::startup_demo() {
                            Ok(path) if path.is_file() => {
                                s.request(crate::Transition::Open(path), tx)
                            }
                            _ => s.notice = "Demo unavailable in this installation".into(),
                        },
                    }
                });
            if let Some(feedback) = look.feedback {
                action = self
                    .tokens
                    .interactive(action)
                    .focus_ring(2. * u, u, feedback.focus)
                    .hover_fill(feedback.hover_fill)
                    .hover_border(feedback.hover_border)
                    .press_border(feedback.press_border);
            }
            if icon_only || height >= 54. * u {
                let size = (if tall { 30. } else { 24. } * u).min(width).min(height);
                let ink = if primary { self.bg } else { self.accent };
                action = action.child(canvas(start_icon(key, ink)).size(size, size).a11y_hidden());
            }
            if !icon_only {
                action = action.child(
                    self.label(
                        if short { compact } else { name },
                        if short {
                            12.
                        } else if tall {
                            16.
                        } else {
                            14.
                        },
                        680.,
                        if primary { self.bg } else { self.ink },
                    )
                    .max_w(width - 6. * u)
                    .truncate()
                    .a11y_hidden(),
                );
            }
            if detailed && !short {
                action = action.child(
                    self.label(
                        description,
                        12.,
                        500.,
                        if primary { self.bg } else { self.dim },
                    )
                    .max_w(width - 8. * u)
                    .truncate()
                    .a11y_hidden(),
                );
            }
            choices = choices.child(action);
        }
        panel.child(body.child(choices))
    }
}

// Static instrument and file symbols. A blank project has no signal to draw.
fn start_icon(key: &str, ink: Color) -> Shape {
    let shape = Shape::new();
    let mark = match key {
        "sound" => shape
            .stroke_with(
                [[2., 5.], [22., 5.], [22., 19.], [2., 19.]],
                true,
                2.,
                Round,
                ink,
            )
            .segment([9., 5.], [9., 19.], 1.5, Round, ink)
            .segment([15., 5.], [15., 19.], 1.5, Round, ink)
            .rounded_rect([7., 5., 4., 8.], 1., ink)
            .rounded_rect([13., 5., 4., 8.], 1., ink),
        "drums" => shape
            .rounded_rect([3., 3., 8., 8.], 2., ink)
            .rounded_rect([13., 3., 8., 8.], 2., ink)
            .rounded_rect([3., 13., 8., 8.], 2., ink)
            .rounded_rect([13., 13., 8., 8.], 2., ink),
        "import" => shape
            .segment([12., 3.], [12., 15.], 2., Round, ink)
            .stroke_with([[7., 10.], [12., 15.], [17., 10.]], false, 2., Round, ink)
            .stroke_with(
                [[3., 15.], [3., 20.], [21., 20.], [21., 15.]],
                false,
                2.,
                Round,
                ink,
            ),
        "record" => shape
            .rounded_rect([8.5, 2., 7., 12.], 3.5, ink)
            .stroke_with(
                [
                    [5., 10.],
                    [6., 14.],
                    [9., 17.],
                    [15., 17.],
                    [18., 14.],
                    [19., 10.],
                ],
                false,
                2.,
                Round,
                ink,
            )
            .segment([12., 17.], [12., 21.], 2., Round, ink)
            .segment([9., 21.], [15., 21.], 2., Round, ink),
        _ => shape
            .stroke_with(
                [[8., 18.], [8., 6.], [20., 3.], [20., 15.]],
                false,
                2.,
                Round,
                ink,
            )
            .segment([8., 9.], [20., 6.], 2., Round, ink)
            .rounded_rect([2., 15., 7., 6.], 3., ink)
            .rounded_rect([14., 12., 7., 6.], 3., ink),
    };
    mark.view_box(24., 24.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Key, KeyEvent, Runtime};

    const KEYS: [&str; 5] = [
        "start-sound",
        "start-drums",
        "start-import",
        "start-record",
        "start-demo",
    ];

    fn blank(size: (f32, f32)) -> anyhow::Result<(rizzdaw_cli::Staging, Runtime<Studio>)> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        // The unsaved backdrop uses null audio in tests.
        let mut studio = Studio::new(crate::Score::welcome_blank(&dir.path().join("Blank.rizz"))?);
        studio.page = Page::Arrange;
        let mut rt = Runtime::new(
            studio,
            |s: &Studio, cx: &mut Cx<Studio>| {
                let (w, h) = cx.window_size();
                Palette::new(s.style, w, h, 1.).detail(s, w, h)
            },
            size,
            Env::new(true, 1.),
        );
        rt.window_focus(true);
        rt.frame(0.);
        Ok((dir, rt))
    }

    #[test]
    fn blank_actions_stay_centered_and_reachable_in_short_and_floating_editors()
    -> anyhow::Result<()> {
        for (w, h) in [
            (1440., 264.),
            (1024., 168.),
            (640., 114.),
            (360., 138.),
            (240., 72.),
        ] {
            let (_dir, rt) = blank((w, h))?;
            let elements = rt.elements();
            let mut left = None;
            let mut right = 0.;
            for key in KEYS {
                let button = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap();
                let [x, y, width, height] = button.rect;
                assert!(button.focusable && !button.disabled, "{key}");
                assert!(width >= 40. && height >= 40. && x > right && y >= 0. && y + height <= h);
                left.get_or_insert(x);
                right = x + width;
            }
            assert!(
                (left.unwrap() - (w - right)).abs() <= 2.,
                "off centre at {w} × {h}"
            );
            if h >= 114. {
                let [x, _, width, _] = rt.presented("start-title").unwrap().0;
                assert!((x + width * 0.5 - w * 0.5).abs() <= 1.);
            }
        }
        Ok(())
    }

    #[test]
    fn silent_start_offers_settings_without_starting_output() -> anyhow::Result<()> {
        for size in [(1024., 168.), (1440., 264.)] {
            let (_dir, mut rt) = blank(size)?;
            let before = rt.state.song.doc().clone();
            assert!(rt.state.null);
            let [_, y, _, height] = rt.presented("start-audio").unwrap().0;
            assert!(y >= 0. && y + height <= rt.presented("start-sound").unwrap().0[1]);
            rt.click("start-audio");
            rt.frame(0.016);
            assert!(rt.state.page == Page::Settings && rt.state.null && !rt.state.playing);
            assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn tab_visits_each_start_action_and_enter_browses_without_editing() -> anyhow::Result<()> {
        let (_dir, mut rt) = blank((1024., 168.))?;
        let doc = rt.state.song.doc().clone();
        rt.update(|_, tx| tx.focus("start-sound", true));
        rt.frame(0.016);
        for key in KEYS {
            assert_eq!(rt.presented_focus_key(), Some(key));
            if key != "start-demo" {
                let tab = KeyEvent::from(Key::Tab);
                rt.key(tab.clone());
                rt.key_up(tab);
                rt.frame(0.016);
            }
        }
        rt.update(|_, tx| tx.focus("start-sound", true));
        rt.frame(0.016);
        let enter = KeyEvent::from(Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        assert!(timeline_tools::sounds_visible(&rt.state));
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert!(!rt.state.playing && !rt.state.timeline.recording);
        Ok(())
    }
}
