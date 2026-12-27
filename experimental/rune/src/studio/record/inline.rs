//! Arrangement audio setup, capture feedback and WAV review.
use super::{El, Length, MAX_BARS, Page, Palette, Phase, Studio, Tx, el};

pub(super) const SETUP_WIDTH: f32 = 640.;
pub(super) const CLICK_WIDTH: f32 = 294.;

// Selection only matters before Arm. During capture the controller owns the
// destination, including while a different lane is selected for inspection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    page: Page,
    session: rizz_core::ProjectId,
    revision: u64,
    generation: u64,
    phase: Phase,
    target: Option<rizz_core::TrackId>,
    midi_owner: Option<rizz_core::TrackId>,
    pub(super) recovery: Option<(usize, usize)>,
}

#[test]
fn cancel_matches_only_the_same_capture_through_count_in() {
    let opening = Stamp {
        page: Page::Record,
        session: rizz_core::ProjectId::new(),
        revision: 4,
        generation: 1,
        phase: Phase::Opening,
        target: Some(rizz_core::TrackId::new()),
        midi_owner: None,
        recovery: None,
    };
    let recording = Stamp {
        phase: Phase::Recording,
        ..opening
    };
    let rearmed = Stamp {
        generation: 2,
        ..recording
    };
    assert!(opening.action("rec-cancel") == recording.action("rec-cancel"));
    assert!(opening.action("rec-cancel") != rearmed.action("rec-cancel"));
    assert!(opening.action("rec-stop") != recording.action("rec-stop"));
}

impl Stamp {
    pub(super) fn new(s: &Studio, phase: Phase) -> Self {
        let take = &s.record.take;
        Self {
            page: s.page,
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            generation: s.record.generation,
            phase,
            target: if phase == Phase::Idle {
                s.song.doc().tracks().get(s.track).map(|t| t.id())
            } else {
                take.track()
            },
            midi_owner: s.midiin.take_owner(),
            recovery: take.recovery_file(),
        }
    }

    pub(super) fn current(self, s: &Studio) -> bool {
        super::controls_available(s) && self == Self::new(s, s.record.take.phase())
    }

    // Only Cancel has the same meaning on either side of the count-in.
    // Keep the generation, destination and every other ownership check.
    fn action(mut self, key: &str) -> Self {
        if key == "rec-cancel" && self.phase == Phase::Opening {
            self.phase = Phase::Recording;
        }
        self
    }

    pub(super) fn current_action(self, s: &Studio, key: &str) -> bool {
        super::controls_available(s)
            && self.action(key) == Self::new(s, s.record.take.phase()).action(key)
    }

    pub(super) fn setup(self, s: &Studio) -> bool {
        matches!(self.phase, Phase::Idle | Phase::Armed) && s.record.scan.is_none()
    }

    fn prefix(self) -> &'static str {
        if self.page == Page::Arrange {
            "arrange-rec"
        } else {
            "rec"
        }
    }

    // Retire held presses on redraw as well as checking the callback stamp.
    fn scope_key(self, row: &str) -> String {
        format!(
            "{}-{row}-{}-{}-{}-{:?}-{:?}-{:?}-{:?}",
            self.prefix(),
            self.session,
            self.revision,
            self.generation,
            std::mem::discriminant(&self.phase),
            self.target,
            self.midi_owner,
            self.recovery
        )
    }

    pub(super) fn scoped(self, key: &str, width: f32, scale: f32, button: El) -> El {
        el().key(self.action(key).scope_key(key))
            .size(width * scale, 28. * scale)
            .child(button.absolute(0., 0.))
    }

    pub(super) fn review_actions(self, p: &Palette) -> Option<(El, f32)> {
        let actions: &[super::Action] = match self.phase {
            Phase::Ready => &[
                ("commit", "Keep", super::commit),
                ("retake", "Retake", super::retake),
                ("discard", "Discard", super::cancel),
            ],
            Phase::Unimportable => &[("dismiss", "Dismiss", super::cancel)],
            _ => return None,
        };
        let width = (actions.len() as f32 * 82. - 6.) * p.scale;
        let mut row = el()
            .key(self.scope_key("review"))
            .size(width, 28. * p.scale);
        for (i, &(key, label, action)) in actions.iter().enumerate() {
            let help = match key {
                "commit" => "Add all passes to the locked track in one undoable edit",
                "retake" => {
                    "Re-arm the original track and start position. Disarm to return to this take."
                }
                "discard" => "Skip placement. No WAVs are deleted.",
                _ => "Close recovery without importing or deleting any files",
            };
            row = row.child(
                p.control(
                    &format!("{}-{key}", self.prefix()),
                    label,
                    76.,
                    key == "commit",
                    move |s| {
                        if self.current(s) {
                            action(s);
                        }
                    },
                )
                .label(format!("{label} audio · {help}"))
                .help(help)
                .press_on_return()
                .absolute(i as f32 * 82. * p.scale, 0.),
            );
        }
        Some((row, width))
    }
}

pub(super) fn count_label(bars: u8) -> &'static str {
    match bars {
        1 => "1 bar",
        2 => "2 bars",
        _ => "Off",
    }
}

pub(super) fn click_controls(s: &Studio, p: &Palette, stamp: Stamp) -> El {
    let u = p.scale;
    let cfg = &s.record.settings;
    let count = count_label(cfg.count_bars);
    let click = if cfg.through_take { "On" } else { "Off" };
    let level = if cfg.volume == 0 {
        "Muted".into()
    } else {
        format!("{}%", cfg.volume)
    };
    let button = |key: &str, label: &str, width, selected, action: fn(&mut Studio)| {
        p.control(key, label, width, selected, move |s| {
            if stamp.current(s) && stamp.setup(s) {
                action(s);
            }
        })
        .press_on_return()
    };
    // A held pointer must not follow a replacement target across a redraw.
    // Keep the path stable when only the click settings change.
    el().key(format!(
        "take-click-{}-{}-{}-{:?}-{}",
        stamp.session,
        stamp.revision,
        stamp.generation,
        stamp.target,
        stamp.phase == Phase::Armed
    ))
    .role("group")
    .label("Count-in and recording metronome")
    .size(CLICK_WIDTH * u, 28. * u)
    .child(
        button(
            "arrange-rec-count",
            &format!("Count-in: {count} ›"),
            120.,
            cfg.count_bars > 0,
            |s| {
                let bars = &mut s.record.settings.count_bars;
                *bars = (*bars + 1) % 3;
            },
        )
        .label(format!("Count-in: {count}, cycle Off, 1 bar, 2 bars"))
        .help("After Start, wait this many bars before recording. A muted click still counts down.")
        .absolute(0., 0.),
    )
    .child(
        button(
            "arrange-rec-click",
            &format!("Click: {click}"),
            78.,
            cfg.through_take,
            |s| {
                s.record.settings.through_take ^= true;
            },
        )
        .label(format!("Metronome during recording: {click}"))
        .help("Play the click during recording, independently of count-in. Use headphones.")
        .absolute(126. * u, 0.),
    )
    .child(
        button(
            "arrange-rec-level",
            &format!("Vol {level} ›"),
            84.,
            false,
            super::next_click_level,
        )
        .label(format!(
            "Count-in and metronome volume: {level}, select next level"
        ))
        .help("Click volume for count-in and recording · 25% steps · Does not change input gain")
        .absolute(210. * u, 0.),
    )
}

pub(super) fn click_warning(
    phase: Phase,
    cfg: &super::Settings,
    error: Option<&str>,
) -> Option<String> {
    if !matches!(phase, Phase::Opening | Phase::Recording) {
        return None;
    }
    if let Some(error) = error {
        return Some(format!("Click muted: {error}"));
    }
    let requested = cfg.through_take || (phase == Phase::Opening && cfg.count_bars > 0);
    (requested && cfg.volume == 0).then(|| "Click muted".into())
}

/// Last measured input bin. A missing bin leaves an empty, labelled trough;
/// only a measured zero represents silence.
fn input_meter(p: &Palette, peak: Option<f32>, caption: &str) -> El {
    let u = p.scale;
    let mut meter = el()
        .key("arrange-input-meter")
        .size(144. * u, 28. * u)
        .role("status")
        .label(caption)
        .child(p.label(caption, 11.5, 600., p.dim).absolute(0., 0.))
        .child(
            el().size(144. * u, 6. * u)
                .radius(2. * u)
                .fill(p.bg)
                .absolute(0., 19. * u),
        );
    if let Some(level) = peak {
        let amount = (1. + level.log10() / 3.).clamp(0., 1.);
        if amount > 0. {
            meter = meter.child(
                el().key("arrange-input-peak")
                    .size(144. * amount * u, 6. * u)
                    .radius(2. * u)
                    .fill(if level >= 1. {
                        p.tokens.danger
                    } else {
                        p.accent
                    })
                    .absolute(0., 19. * u),
            );
        }
    }
    meter.help("Recorder input peak · −60 to 0 dBFS · Monitoring off")
}

pub(super) fn row(
    s: &Studio,
    p: &Palette,
    w: f32,
    stamp: Stamp,
    seconds: Option<f64>,
    peak: Option<f32>,
) -> El {
    let u = p.scale;
    let take = &s.record.take;
    let cfg = &s.record.settings;
    if stamp.setup(s) {
        if w >= SETUP_WIDTH * u {
            return setup(s, p, w, stamp);
        }
        // Keep the target and Start/Disarm fixed on narrow split views.
        let width = SETUP_WIDTH * u;
        return rune::row()
            .size(w, 36. * u)
            .scroll_x()
            .items_center()
            .child(setup(s, p, width, stamp).min_w(width))
            .child(click_controls(s, p, stamp).min_w(CLICK_WIDTH * u));
    }

    if matches!(stamp.phase, Phase::Ready | Phase::Unimportable) {
        return file_row(s, p, w, stamp, take.path());
    }
    let mut row = el().size(w, 36. * u).role("group").label(format!(
        "Audio to track {} · Monitoring off",
        super::target_name(s)
    ));
    let mut x = 8.;
    if stamp.phase == Phase::Recording {
        // The recorder measures the current pass, excluding the count-in.
        // Keep a missing clock distinct from a measured zero.
        let time = seconds
            .and_then(|secs| std::time::Duration::try_from_secs_f64(secs).ok())
            .map_or_else(|| "–:–".into(), crate::performance_take::clock);
        row = row.child(
            el().size(104. * u, 24. * u)
                .radius(4. * u)
                .fill(p.tokens.danger.alpha(0.14))
                .center()
                .child(
                    p.label(format!("REC  {time}"), 13., 750., p.tokens.danger)
                        .key("arrange-rec-clock")
                        .help("Elapsed time in this audio pass · Input monitoring off"),
                )
                .absolute(x * u, 6. * u),
        );
        x += 114.;
        if w >= 580. * u {
            let caption = match peak {
                None => "Input · Waiting",
                Some(0.) => "Input · Silence",
                Some(v) if v >= 1. => "Input · Full scale",
                Some(_) => "Input peak",
            };
            row = row.child(input_meter(p, peak, caption).absolute(x * u, 4. * u));
            x += 156.;
        }
    }
    let route = &super::routes(cfg)[usize::from(cfg.stereo)];
    let hint = match stamp.phase {
        Phase::Idle | Phase::Armed => "Scanning input devices…",
        Phase::Opening => "Cancel to skip this take",
        Phase::Finalizing => "Waiting for the WAV check",
        _ if cfg.length == Length::Manual => "Stop to review · Cancel skips placement",
        _ => "Auto-stop after final pass · Cancel skips placement",
    };
    let input = format!(
        "{hint}   /   {} · {route} · Monitor off",
        super::device_name(&s.record)
    );
    let text = match click_warning(stamp.phase, cfg, take.click_error()) {
        Some(warning) => format!("{warning}   /   {input}"),
        None => input,
    };
    row.child(
        p.label(&text, 12., 550., p.ink)
            .key("arrange-rec-feedback")
            .w((w - (x + 8.) * u).max(1.))
            .truncate_middle()
            .help(text)
            .absolute(x * u, 10. * u),
    )
}

pub(super) fn file_row(
    s: &Studio,
    p: &Palette,
    w: f32,
    stamp: Stamp,
    file: Option<&std::path::Path>,
) -> El {
    let u = p.scale;
    let prefix = stamp.prefix();
    let mut row = el().key(stamp.scope_key("files")).size(w, 36. * u);
    let mut x = 8.;
    let mut y = 10.;
    let text = if let Some(file) = file {
        let path = file.to_owned();
        let label = if stamp.phase == Phase::Ready && s.record.take.pass() > 1 {
            "Reveal first WAV"
        } else {
            "Reveal WAV"
        };
        row = row.child(
            p.control(
                &format!("{prefix}-reveal"),
                label,
                124.,
                stamp.phase == Phase::Unimportable,
                |_| {},
            )
            .label(format!("{label} · {}", file.display()))
            .help(path.display().to_string())
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if stamp.current(s)
                    && s.record.take.path() == Some(path.as_path())
                    && let Err(e) = tx.reveal_path(path.clone())
                {
                    s.notice = format!("Reveal WAV: {e}");
                }
            })
            .press_on_return()
            .absolute(x * u, 4. * u),
        );
        x += 130.;
        if let Some((index, total)) = stamp.recovery
            && total > 1
        {
            row = row.child(
                p.control(
                    &format!("{prefix}-next-file"),
                    &format!("{index}/{total}  ›"),
                    64.,
                    false,
                    move |s| {
                        if stamp.current(s) {
                            s.record.take.next_recovery_file();
                        }
                    },
                )
                .label(format!("Recovery WAV {index} of {total}, select next file"))
                .press_on_return()
                .absolute(x * u, 4. * u),
            );
            x += 70.;
        }
        // A long filename must never truncate the safety message.
        let safety = if stamp.phase == Phase::Unimportable {
            "Dismiss deletes nothing"
        } else {
            "WAVs stay on disk"
        };
        let stacked = w < (x + 310.) * u;
        row = row.child(
            p.label(safety, 12., 600., p.ink)
                .key(format!("{prefix}-safety"))
                .absolute(x * u, if stacked { 1. } else { y } * u),
        );
        if stacked {
            y = 18.;
        } else {
            x += 156.;
        }
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if stamp.phase == Phase::Ready && stamp.page == Page::Arrange {
            format!("{}   /   {name}", super::start_position(s))
        } else {
            name.into_owned()
        }
    } else {
        "No WAV path available · No files will be deleted".into()
    };
    row.child(
        p.label(&text, 12., 550., p.ink)
            .key(format!("{prefix}-feedback"))
            .w((w - (x + 8.) * u).max(1.))
            .truncate_middle()
            .help(text)
            .absolute(x * u, y * u),
    )
}

fn setup(s: &Studio, p: &Palette, w: f32, stamp: Stamp) -> El {
    let cfg = &s.record.settings;
    let u = p.scale;
    let mut row = el()
        .key(stamp.scope_key("setup"))
        .size(w, 36. * u)
        .role("group")
        .label(format!(
            "Audio input and take length · Track {} · Monitoring off",
            super::target_name(s)
        ));
    let mut x = 8.;
    let button = |key: &str, label: &str, width, selected, action: fn(&mut Studio)| {
        p.control(
            &format!("arrange-rec-{key}"),
            label,
            width,
            selected,
            move |s| {
                if stamp.current(s) && s.record.scan.is_none() {
                    action(s);
                }
            },
        )
        .press_on_return()
    };
    if !s.null && !s.lost {
        row = row.child(
            button("scan", "Rescan", 62., false, super::scan)
                .label("Rescan audio input devices")
                .help("List available inputs without opening a recording stream")
                .absolute(x * u, 4. * u),
        );
        x += 67.;
    }
    // Reserve the other seven controls, including the pass count, so nothing
    // moves when switching from Manual to a bounded take at the window floor.
    let width = (w / u - x - 8. - 477.).min(280.);
    let device = super::device_name(&s.record);
    let selectable = !s.record.devices.is_empty() || s.record.missing();
    let choice = if selectable {
        button("device", "", width, false, |s| s.record.next_device())
            .label(format!("Audio input: {device}, select next device"))
    } else {
        el().size(width * u, 28. * u).center()
    };
    let caption = if selectable {
        format!("{device} ›")
    } else {
        device.clone()
    };
    row = row.child(
        choice
            .help(format!(
                "{device} · Start opens the input. Monitoring stays off."
            ))
            .child(
                p.label(caption, 12., 650., p.ink)
                    .w((width - 10.) * u)
                    .truncate_middle(),
            )
            .absolute(x * u, 4. * u),
    );
    x += width + 5.;

    let first = cfg.channel + 1;
    let route = if cfg.stereo {
        format!("Stereo {first}–{}", first + 1)
    } else {
        format!("Mono {first}")
    };
    row = row.child(
        button("route", &format!("{route} ›"), 96., false, |s| {
            s.record.settings.stereo ^= true
        })
        .label(format!("Input route: {route}, switch mono or stereo"))
        .help("Switch between mono and a stereo pair")
        .absolute(x * u, 4. * u),
    );
    x += 101.;
    row = row
        .child(
            button("channel-down", "−", 32., false, super::channel_down)
                .label(format!("Decrease first input channel, currently {first}"))
                .absolute(x * u, 4. * u),
        )
        .child(
            button("channel-up", "+", 32., false, super::channel_up)
                .label(format!("Increase first input channel, currently {first}"))
                .absolute((x + 37.) * u, 4. * u),
        );
    x += 74.;

    let bars = match cfg.length {
        Length::Bars(n) if n > 1 => format!("{n} bars"),
        _ => "1 bar".into(),
    };
    type Mode<'a> = (
        &'static str,
        &'a str,
        f32,
        bool,
        &'static str,
        fn(&mut Studio),
    );
    let modes: [Mode<'_>; 3] = [
        (
            "manual",
            "Manual",
            64.,
            cfg.length == Length::Manual,
            "One pass from the cursor until Stop",
            |s| super::set_length(s, Length::Manual),
        ),
        (
            "length",
            &bars,
            76.,
            matches!(cfg.length, Length::Bars(_)),
            "Fixed bars from the cursor · Press again to double the length",
            |s| match s.record.settings.length {
                Length::Bars(n) if n < MAX_BARS => super::next_length(s),
                _ => super::set_length(s, Length::Bars(1)),
            },
        ),
        (
            "punch",
            "Punch",
            60.,
            cfg.length == Length::PunchLoop,
            "Punch the project loop range · Set Loop selection before arming",
            |s| super::set_length(s, Length::PunchLoop),
        ),
    ];
    for (key, label, size, selected, hint, action) in modes {
        let state = if selected { "selected" } else { "not selected" };
        let caption = if key == "length" {
            format!("{label} ›")
        } else {
            label.into()
        };
        row = row.child(
            button(key, &caption, size, selected, action)
                .label(format!("Take length: {label}, {state}. {hint}"))
                .help(hint)
                .absolute(x * u, 4. * u),
        );
        x += size + 5.;
    }
    let limit = super::pass_limit(s);
    if limit > 1 || cfg.passes > 1 {
        row = row.child(
            button(
                "passes",
                &format!("Passes {} ›", cfg.passes),
                82.,
                cfg.passes > 1,
                super::next_pass,
            )
            .label(format!(
                "Recording passes: {}, select next count",
                cfg.passes
            ))
            .help(format!(
                "Up to {limit} passes · Keep stacks all passes at the same start"
            ))
            .absolute(x * u, 4. * u),
        );
    } else {
        row = row.child(
            p.label("1 pass", 12., 550., p.dim)
                .absolute((x + 10.) * u, 10. * u),
        );
    }
    // Use only spare space after the reserved pass selector for input status.
    let status_x = x + 92.;
    if w / u - status_x >= 154. {
        let status = if s.null || s.lost {
            "Input · Unavailable"
        } else {
            "Start opens the input"
        };
        row = row.child(
            el().size(144. * u, 28. * u)
                .key("arrange-rec-monitor")
                .child(input_meter(p, None, status))
                .help(format!("Destination: {} · Arm locks this track. Only Start opens input. Use direct monitoring on your interface.", super::target_name(s)))
                .absolute(status_x * u, 4. * u),
        );
    }
    row
}
