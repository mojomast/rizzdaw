//! Modal overlays: keyboard help, style gallery, developer diagnostics.
use super::{Palette, Studio, Style};
use rizzdaw_rune::design::{Direction, tooltip, tooltip_keys};
use rune::{El, el};

#[derive(Clone, Copy, PartialEq)]
enum Modal {
    Help,
    Styles,
    Diagnostics,
}

#[derive(Default)]
pub struct State {
    modal: Option<Modal>,
}

impl State {
    pub fn modal(&self) -> bool {
        self.modal.is_some()
    }
    pub fn close_modal(&mut self) {
        self.modal = None;
    }
}

pub fn help(s: &mut Studio) {
    s.dock.modal = Some(Modal::Help);
}
pub fn styles(s: &mut Studio) {
    s.dock.modal = Some(Modal::Styles);
}
pub fn diagnostics(s: &mut Studio) {
    if s.dock.modal == Some(Modal::Diagnostics) {
        s.dock.close_modal();
    } else {
        refresh(s);
        s.dock.modal = Some(Modal::Diagnostics);
    }
}

fn refresh(s: &mut Studio) {
    if !s.lost {
        s.frame = Some(s.song.ctl.telemetry());
    }
}

pub fn overlay(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let Some(mode) = s.dock.modal else {
        return el();
    };
    let u = p.scale;
    let title = match mode {
        Modal::Help => "Keyboard shortcuts",
        Modal::Styles => "Style gallery",
        Modal::Diagnostics => "Audio snapshot",
    };
    let (width, height) = if mode == Modal::Diagnostics {
        (
            (w / u - 16.).clamp(300., 880.),
            (h / u - 16.).clamp(184., 540.),
        )
    } else {
        (880., 476.)
    };
    let dialog = el()
        .key("dock-dialog")
        .role("dialog")
        .label(title)
        .modal(true, |s: &mut Studio| s.dock.close_modal())
        .size(width * u, height * u)
        .fill(p.panel)
        .radius(8. * u)
        .border(1., p.dim)
        .child(
            p.label(title, if width < 340. { 17. } else { 20. }, 700., p.accent)
                .absolute(24. * u, 19. * u),
        )
        .child(
            tooltip_keys(
                p.control("dock-dismiss", "Close   Esc", 104., false, |s| {
                    s.dock.close_modal()
                }),
                "Close this dialog",
                ["Esc"],
            )
            .absolute((width - 128.) * u, 18. * u),
        );
    let dialog = match mode {
        Modal::Help => shortcuts(dialog, p),
        Modal::Styles => gallery(dialog, s, p),
        Modal::Diagnostics => telemetry(dialog, s, p, width, height),
    };
    el().absolute(0., 0.)
        .size(w, h)
        .center()
        .fill(p.bg.alpha(0.72))
        .child(dialog)
}

fn shortcuts(mut dialog: El, p: &Palette) -> El {
    let u = p.scale;
    let rows = [
        ("Ctrl+K", "Search commands"),
        ("Ctrl+N / O", "New / open project"),
        ("Ctrl+S / Ctrl+Shift+S", "Save / save as"),
        ("Ctrl+I", "Import audio"),
        ("Space / Shift+Space", "Play / stop or pause"),
        ("Arrows / Enter", "Select / seek"),
        ("L / S", "Loop / split at playhead"),
        ("Ctrl+Z / Y", "Undo / redo"),
        ("Ctrl+C / X / V", "Copy / cut / paste"),
        ("Ctrl+A / D", "Select all / duplicate"),
        ("Ctrl+J", "Consolidate clips"),
        ("Delete", "Delete selection"),
        ("Ctrl+1 / 2 / 3", "Arrange / mixer / devices"),
        ("Ctrl+4 / Ctrl+E", "Edit / open selected source"),
        ("Ctrl+5 / 6", "Notes / drums"),
        ("Ctrl+7 / 8 / 9", "Browser / output / routing"),
        (
            "Ctrl+Shift+2 / 3 / 4 / 7",
            "Float or re-dock mixer / devices / editor / browser",
        ),
        ("Alt+1 / 2 / 3", "Notes / drums / sampler"),
        ("Alt+4 / 5 / 6", "Record / routing / ideas"),
        ("Ctrl++ / Ctrl+−", "Zoom in / out"),
        ("Ctrl+0", "Fit song"),
        ("I", "Inspector"),
        ("Tab", "Bottom dock"),
        ("F12", "Audio snapshot"),
        ("Esc", "Dismiss / return to Arrange"),
    ];
    for (i, (keys, action)) in rows.into_iter().enumerate() {
        let x = 24. + 426. * (i / 12) as f32;
        let y = 65. + 30. * (i % 12) as f32;
        dialog = dialog.child(
            el().size(406. * u, 28. * u)
                .fill(p.bg)
                .absolute(x * u, y * u)
                .child(
                    p.label(super::commands::shortcut(keys), 13., 650., p.accent)
                        .absolute(10. * u, 5. * u),
                )
                .child(p.label(action, 13., 550., p.dim).absolute(176. * u, 5. * u)),
        );
    }
    dialog.child(
        p.label(
            super::commands::shortcut("Arrange shortcuts apply outside text fields. Ctrl+K searches commands. Ctrl+Q quits the entire RizzDAW application."),
            12.,
            500.,
            p.dim,
        )
        .absolute(24. * u, 437. * u),
    )
}

fn gallery(mut dialog: El, s: &Studio, p: &Palette) -> El {
    let u = p.scale;
    for (i, (direction, style)) in Direction::ALL
        .into_iter()
        .zip([Style::Precision, Style::Instrument, Style::Minimal])
        .enumerate()
    {
        let t = direction.tokens();
        let selected = style == s.style;
        let mut card = el()
            .size(268. * u, 346. * u)
            .fill(t.background)
            .radius(t.panel_radius * u)
            .border(1., if selected { t.accent } else { t.stroke })
            .child(
                p.label(direction.name(), 17., 700., t.text)
                    .absolute(16. * u, 18. * u),
            )
            .child(
                p.label("001.1     /     120.0 BPM", 13., 600., t.secondary)
                    .absolute(16. * u, 48. * u),
            );
        for (j, color) in t.tracks.into_iter().enumerate() {
            card = card.child(
                el().size(236. * u, 29. * u)
                    .fill(t.raised)
                    .absolute(16. * u, (89. + j as f32 * 35.) * u)
                    .child(
                        el().size((155. - j as f32 * 32.) * u, 25. * u)
                            .fill(color)
                            .radius(t.control_radius * u)
                            .absolute((2. + j as f32 * 46.) * u, 2. * u),
                    ),
            );
        }
        for (j, (name, color)) in [("Ready", t.ok), ("Solo", t.warning), ("Mute", t.danger)]
            .into_iter()
            .enumerate()
        {
            card = card.child(
                el().size(74. * u, 30. * u)
                    .center()
                    .fill(t.panel)
                    .radius(t.control_radius * u)
                    .child(p.label(name, 13., 650., color))
                    .absolute((16. + 81. * j as f32) * u, 216. * u),
            );
        }
        let apply = tooltip(
            t.interactive(
                el().key(format!("dock-style-{i}"))
                    .role("button")
                    .label(format!("Use {}", direction.name()))
                    .checked(selected)
                    .size(236. * u, 40. * u)
                    .center()
                    .radius(t.control_radius * u)
                    .fill(t.accent)
                    .child(p.label(
                        if selected {
                            "Current style"
                        } else {
                            "Apply style"
                        },
                        14.,
                        650.,
                        t.background,
                    )),
            )
            .on_press(move |s: &mut Studio| s.set_style(style)),
            format!("Apply {} to the studio", direction.name()),
        );
        dialog = dialog.child(
            card.child(apply.absolute(16. * u, 288. * u))
                .absolute((24. + 282. * i as f32) * u, 66. * u),
        );
    }
    dialog.child(
        p.label(
            "Choose a style to apply it immediately to this session.",
            13.,
            500.,
            p.dim,
        )
        .absolute(24. * u, 435. * u),
    )
}

fn peak_reading(meter: Option<&rizz_core::engine_api::MeterFrame>) -> String {
    let Some(m) = meter.filter(|m| {
        m.peak_l.is_finite() && m.peak_r.is_finite() && m.peak_l >= 0. && m.peak_r >= 0.
    }) else {
        return "Unknown".into();
    };
    let peak = m.peak_l.max(m.peak_r);
    if peak == 0. {
        "Silence".into()
    } else {
        format!("Signal · {:.1} dBFS", 20. * peak.log10())
    }
}

fn telemetry(dialog: El, s: &Studio, p: &Palette, width: f32, height: f32) -> El {
    let u = p.scale;
    let playback = s.playback_status();
    let frame = playback.frame;
    let track = s.song.doc().tracks().get(s.track);
    let track_meter = track.and_then(|t| frame?.tracks.get(&t.id()));
    let mix = match track {
        Some(t) => format!("{} · {}", playback.mix, t.name()),
        None => playback.mix.to_owned(),
    };
    // MeterWindow retains readings across empty drains; neither peak is a
    // claim about the current block or sound reaching a physical speaker.
    let mut rows = vec![
        (
            "diag-output",
            "Audio output",
            playback.output_detail.to_owned(),
        ),
        ("diag-transport", "Transport", playback.transport.to_owned()),
        ("diag-mix", "Selected track · Mixer", mix),
        (
            "diag-link",
            "Optional local pairing",
            s.link.label().to_owned(),
        ),
        ("diag-track", "Last track peak", peak_reading(track_meter)),
        (
            "diag-master",
            "Last master peak",
            peak_reading(frame.and_then(|f| f.master.as_ref())),
        ),
    ];
    if let Some(frame) = frame {
        let a = frame.status;
        rows.extend([
            ("diag-rate", "Sample rate", format!("{} Hz", a.sample_rate)),
            (
                "diag-block",
                "Block size",
                format!("{} frames", a.block_size),
            ),
            (
                "diag-position",
                "Position",
                format!("{} samples", a.position_samples),
            ),
            (
                "diag-time",
                "Musical time",
                format!("{} ticks", frame.position_ticks),
            ),
            (
                "diag-avg",
                "Callback load · average",
                format!("{:.2}%", a.callback_load_pct_avg),
            ),
            (
                "diag-peak",
                "Callback load · peak",
                format!("{:.2}%", a.callback_load_pct_max_recent),
            ),
            ("diag-xruns", "Xruns", a.xrun_count.to_string()),
            (
                "diag-missed",
                "Missed plans",
                a.missed_plan_count.to_string(),
            ),
            (
                "diag-clipped",
                "Clipped samples",
                a.master_clip_count.to_string(),
            ),
        ]);
    }
    rows.push((
        "diag-offline",
        "Offline inserts",
        s.song.ctl.offline_inserts().to_string(),
    ));
    rows.push((
        "diag-waveforms",
        "Verified waveforms",
        s.song.peaks.len().to_string(),
    ));
    let columns = if width < 640. { 1 } else { 2 };
    let stride = (width - 48.) / columns as f32;
    let mut grid = el().size(
        (width - 48.) * u,
        rows.len().div_ceil(columns) as f32 * 53. * u,
    );
    for (i, (key, name, value)) in rows.into_iter().enumerate() {
        let detail = format!("{name}: {value}");
        grid = grid.child(
            el().size((stride - 8.) * u, 48. * u)
                .fill(p.bg)
                .absolute(
                    (i % columns) as f32 * stride * u,
                    (i / columns) as f32 * 53. * u,
                )
                .child(p.label(name, 12., 550., p.dim).absolute(10. * u, 3. * u))
                .child(
                    p.label(value, 14., 650., p.accent)
                        .key(key)
                        .role("status")
                        .label(detail.clone())
                        .max_w((stride - 28.) * u)
                        .truncate()
                        .help_when_truncated(detail)
                        .absolute(10. * u, 22. * u),
                ),
        );
    }
    dialog
        .child(
            el().key("diag-scroll")
                .absolute(24. * u, 60. * u)
                .size((width - 48.) * u, (height - 116.) * u)
                .scroll(rune::ScrollSpec::default())
                .child(grid),
        )
        .child(
            p.label(
                "Engine peaks do not confirm speaker output.",
                13.,
                500.,
                p.dim,
            )
            .max_w((width - 168.) * u)
            .truncate()
            .help_when_truncated("Engine peaks do not confirm speaker output.")
            .absolute(24. * u, (height - 41.) * u),
        )
        .child(
            tooltip(
                p.control("dock-refresh", "Refresh", 104., false, refresh),
                "Read the latest engine telemetry snapshot",
            )
            .absolute((width - 128.) * u, (height - 46.) * u),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    fn studio() -> anyhow::Result<Studio> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        Ok(Studio::new(crate::Score::load(&path, true)?))
    }

    fn settle_recovery_scan(s: &mut Studio) -> anyhow::Result<()> {
        s.recovery.tick_result(&s.song.ctl)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while s.recovery.next_wake().is_some() {
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "recovery discovery never settled"
            );
            std::thread::yield_now();
            s.recovery.tick_result(&s.song.ctl)?;
        }
        Ok(())
    }

    fn status(rt: &Runtime<Studio>, key: &str) -> String {
        let element = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        assert_eq!(element.role, "status");
        element.label.expect("accessible status")
    }

    #[test]
    fn floating_devices_keep_forge_and_master_guard_on_arrange_return() -> anyhow::Result<()> {
        use crate::{Page, float::Panel, layout::BottomTab};
        use rune::{AppSpec, Key, KeyEvent};

        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Lead.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.paths.local = dir.path().join("profile");
        s.ui_zoom = 1.;
        let track = s.song.ctl.add_forge_track("Gold Finch")?;
        s.song.ctl.rename_track(track, "Lead")?;
        s.song.reindex();
        let before = s.song.doc().clone();
        let index = before
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        s.select_clip(index, 0);
        let clip = before.tracks()[index].clips()[0].id();
        let slot = before.tracks()[index].native_instrument().unwrap().id;
        let depth = s.song.ctl.undo_stack().undo_len();
        let selection = |s: &Studio| {
            let selected = &s.song.doc().tracks()[s.track];
            assert_eq!(selected.id(), track);
            assert_eq!(selected.native_instrument().unwrap().id, slot);
            assert_eq!(s.selected().unwrap().id(), clip);
            assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
            assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);
        };
        let rack = |rt: &Runtime<Studio>, master: bool| {
            selection(&rt.state);
            let elements = rt.elements();
            let face = |key: &str| {
                elements
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key}"))
            };
            let forge = face("fx-forge");
            assert_eq!(forge.disabled, master);
            let title = face("fx-title").text.as_deref().unwrap();
            if master {
                assert_eq!(title, "Master output");
                assert_eq!(forge.label.as_deref(), Some("Forge needs a track"));
                assert!(forge.help.as_deref().unwrap().contains("Choose Track"));
                assert!(!forge.focusable && rt.find("forge-edit").is_none());
            } else {
                assert!(title.contains("Lead") && title.contains("Instrument: Forge · Gold Finch"));
                assert!(!face("forge-edit").disabled);
            }
        };

        let size = (1440., 900.);
        let mut rt = crate::studio_input(AppSpec::without_init("Studio", size, crate::view), s)
            .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        rt.click("bottom-tab-devices");
        rt.frame(0.016);
        rack(&rt, false);
        rt.click("bottom-float");
        rt.frame(0.016);
        assert!(Panel::Devices.floated(&rt.state) && rt.find("fx-rack").is_none());
        let host = rt.state.float_handles[Panel::Devices.key()]
            .key()
            .to_owned();
        rt.with_window(&host, |w| {
            w.window_focus(true);
            w.frame(0.);
            rack(w, false);
            w.click("fx-master");
            w.frame(0.016);
            rack(w, true);
            let (x, y) = w.find("fx-forge").unwrap();
            w.pointer_down(x, y);
            w.pointer_up(x, y);
            w.frame(0.016);
            assert!(w.state.forge.open && !w.state.song.ctl.forge_edit_active());
            rack(w, true);
        })
        .expect("floating Devices window");

        rt.window_focus(true);
        rt.click("bottom-zoom");
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.state.page == Page::Devices);
        #[cfg(feature = "workspace-experimental")]
        assert!(rt.find("page-redock").is_some() && rt.find("fx-rack").is_none());
        // Zoom removed the dock toolbar. Send Escape from a mounted page control.
        let target = if rt.find("page-redock").is_some() {
            "page-redock"
        } else {
            "fx-master"
        };
        rt.update(|_, tx| tx.focus(target, true));
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some(target));
        let escape = KeyEvent::from(Key::Escape);
        rt.key(escape.clone());
        rt.key_up(escape);
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.state.page == Page::Arrange);
        assert_eq!(rt.presented_focus_key(), Some("arrangement"));
        assert!(Panel::Devices.floated(&rt.state) && rt.find("fx-rack").is_none());
        rt.with_window(&host, |w| {
            w.frame(0.016);
            rack(w, true);
        })
        .expect("same Devices window after Escape");

        // Let the shared window's close callback transfer ownership back to the dock.
        assert!(rt.request_close_window(&host));
        rt.frame(0.016);
        assert!(rt.shared_window_keys().is_empty() && !Panel::Devices.floated(&rt.state));
        assert!(rt.state.bottom_tab_visible(BottomTab::Devices));
        rack(&rt, true);
        rt.click("fx-track");
        rt.frame(0.016);
        rack(&rt, false);
        Ok(())
    }

    #[test]
    fn playback_status_first_idle_frame_resolves_unknown_once() -> anyhow::Result<()> {
        let mut s = studio()?;
        // Keep asynchronous browser discovery out of the main window poll.
        s.layout.float_browser = true;
        s.ui_zoom = 1.;
        settle_recovery_scan(&mut s)?;
        let mut rt = Runtime::new(s, crate::view, (1200., 700.), Env::new(true, 1.));
        rt.frame(0.);
        assert!(status(&rt, "footer-status").contains("Transport: Unknown"));
        rt.update(|s, tx| {
            assert!(crate::poll(s, 0., tx), "first idle snapshot must repaint");
            assert!(
                !crate::poll(s, 0., tx),
                "idle snapshots must not keep repainting"
            );
        });
        rt.frame(0.016);
        assert!(status(&rt, "footer-status").contains("Transport: Stopped"));
        Ok(())
    }

    #[test]
    fn playback_status_diagnostics_keeps_scroll_and_actions_in_zoomed_window() -> anyhow::Result<()>
    {
        let mut s = studio()?;
        diagnostics(&mut s);
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| overlay(s, &Palette::new(s.style, 320., 200., 1.), 320., 200.),
            (320., 200.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let elements = rt.elements();
        let bounds = |key: &str| {
            let [x, y, w, h] = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect;
            assert!(
                x >= 0. && y >= 0. && x + w <= 320. && y + h <= 200.,
                "{key}"
            );
            (y, y + h)
        };
        bounds("dock-dialog");
        let (top, bottom) = bounds("diag-scroll");
        assert!(
            bounds("dock-dismiss").1 <= top && top < bottom && bottom <= bounds("dock-refresh").0
        );
        Ok(())
    }

    #[test]
    fn playback_status_separates_engine_peaks_from_output_and_transport() -> anyhow::Result<()> {
        use rizz_core::engine_api::{MeterFrame, MeterTarget};
        let mut s = studio()?;
        diagnostics(&mut s);
        let id = s.song.doc().tracks()[0].id();
        let frame = s.frame.as_mut().unwrap();
        frame.status.playing = true;
        frame.tracks.clear();
        frame.master = Some(MeterFrame {
            target: MeterTarget::Master,
            peak_l: 0.,
            peak_r: 0.5,
            rms_l: 0.,
            rms_r: 0.,
        });
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| overlay(s, &Palette::new(s.style, 700., 620., 1.), 700., 620.),
            (700., 620.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        assert!(status(&rt, "diag-output").contains("Silent driver"));
        assert!(status(&rt, "diag-output").contains("Settings → Retry output"));
        assert!(status(&rt, "diag-transport").contains("Playing"));
        assert!(status(&rt, "diag-master").contains("Signal · -6.0 dBFS"));
        assert!(status(&rt, "diag-track").contains("Unknown"));
        rt.update(|s, _| {
            let frame = s.frame.as_mut().unwrap();
            frame.status.playing = false;
            frame.tracks.insert(
                id,
                MeterFrame {
                    target: MeterTarget::Track(id),
                    peak_l: 0.,
                    peak_r: 0.,
                    rms_l: 0.,
                    rms_r: 0.,
                },
            );
            frame.master.as_mut().unwrap().peak_l = f32::NAN;
        });
        rt.frame(0.016);
        assert!(status(&rt, "diag-transport").contains("Stopped"));
        assert!(status(&rt, "diag-track").contains("Silence"));
        assert!(status(&rt, "diag-master").contains("Unknown"));
        rt.update(|s, _| {
            let peak = s.frame.as_mut().unwrap().master.as_mut().unwrap();
            peak.peak_l = 0.000001;
            peak.peak_r = 0.;
        });
        rt.frame(0.016);
        assert!(status(&rt, "diag-master").contains("Signal · -120.0 dBFS"));
        rt.update(|s, _| s.lost = true);
        rt.frame(0.016);
        assert!(status(&rt, "diag-output").contains("Unavailable"));
        for key in ["diag-transport", "diag-track", "diag-master"] {
            assert!(status(&rt, key).contains("Unknown"), "stale {key}");
        }
        Ok(())
    }

    #[test]
    fn playback_status_footer_tracks_mix_without_claiming_audibility() -> anyhow::Result<()> {
        let mut s = studio()?;
        s.notice.clear();
        let id = s.song.doc().tracks()[0].id();
        let other = s.song.doc().tracks()[1].id();
        s.song.ctl.set_solo(other, true)?;
        let mut rt = Runtime::new(s, crate::view, (1200., 700.), Env::new(true, 1.));
        rt.frame(0.);
        let detail = status(&rt, "footer-status");
        for fact in [
            "Silent driver",
            "Agent Link off",
            "Excluded by solo",
            "Settings → Retry output",
        ] {
            assert!(detail.contains(fact), "{detail}");
        }
        rt.update(|s, _| {
            s.song.ctl.set_solo(id, true).unwrap();
            s.song.ctl.set_mute(id, true).unwrap();
        });
        rt.frame(0.016);
        let detail = status(&rt, "footer-status");
        assert!(
            detail.contains("Muted") && detail.contains("Solo"),
            "{detail}"
        );
        assert!(!detail.contains("Excluded"));
        Ok(())
    }

    #[test]
    fn modals_do_not_edit_the_session() -> anyhow::Result<()> {
        let mut s = studio()?;
        let before = s.song.doc().clone();
        styles(&mut s);
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| {
                overlay(s, &Palette::new(s.style, 1100., 620., 1.), 1100., 620.)
            },
            (1100., 620.),
            Env::new(true, 1.),
        );
        rt.click("dock-style-2");
        assert!(rt.state.style == Style::Minimal);
        rt.click("dock-dismiss");
        assert!(!rt.state.dock.modal());
        diagnostics(&mut rt.state);
        assert!(rt.state.frame.as_ref().is_some_and(|f| f.null_audio));
        diagnostics(&mut rt.state);
        assert!(!rt.state.dock.modal());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }
}
