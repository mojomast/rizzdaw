//! The second row stays in place through setup, capture and WAV review.
use super::{El, Length, MAX_BARS, Palette, Phase, Studio, Tx, el};

// Selection only matters before Arm. During capture the controller owns the
// destination, including while a different lane is selected for inspection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    session: rizz_core::ProjectId,
    revision: u64,
    generation: u64,
    phase: Phase,
    target: Option<rizz_core::TrackId>,
    recovery: Option<(usize, usize)>,
}

impl Stamp {
    pub(super) fn new(s: &Studio, phase: Phase) -> Self {
        let take = &s.record.take;
        Self {
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            generation: s.record.generation,
            phase,
            target: take
                .track()
                .or_else(|| s.song.doc().tracks().get(s.track).map(|t| t.id())),
            recovery: take.recovery_file(),
        }
    }

    pub(super) fn current(self, s: &Studio) -> bool {
        super::inline_available(s) && self == Self::new(s, s.record.take.phase())
    }
}

pub(super) fn row(s: &Studio, p: &Palette, w: f32, stamp: Stamp) -> El {
    let u = p.scale;
    let mut row = el().size(w, 36. * u);
    let take = &s.record.take;
    let cfg = &s.record.settings;
    if matches!(stamp.phase, Phase::Idle | Phase::Armed) && s.record.scan.is_none() {
        let width = w.max(640. * u);
        let setup = setup(s, p, width, stamp).min_w(width);
        return if width > w {
            rune::row().size(w, 36. * u).scroll_x().child(setup)
        } else {
            setup
        };
    }

    let mut x = 8.;
    let text = if let Some(file) = take.path() {
        let path = file.to_owned();
        let label = if stamp.phase == Phase::Ready && take.pass() > 1 {
            "Reveal first WAV"
        } else {
            "Reveal WAV"
        };
        row = row.child(
            p.control("arrange-rec-reveal", label, 124., false, |_| {})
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
                    "arrange-rec-next-file",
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
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let hint = if stamp.phase == Phase::Unimportable {
            "Dismiss keeps files on disk".into()
        } else {
            super::start_position(s)
        };
        format!("{hint}   /   {name}")
    } else {
        let route = &super::routes(cfg)[usize::from(cfg.stereo)];
        let hint = match stamp.phase {
            Phase::Idle | Phase::Armed => "Scanning input devices…",
            Phase::Finalizing => "Saved files stay on disk",
            _ if cfg.length == Length::Manual => "Stop to review · Cancel skips placement",
            _ => "Auto-stop after final pass · Cancel skips placement",
        };
        format!("{hint}   /   {} · {route}", super::device_name(&s.record))
    };
    row.child(
        p.label(&text, 12., 550., p.ink)
            .w((w - (x + 8.) * u).max(1.))
            .truncate_middle()
            .help(text)
            .absolute(x * u, 10. * u),
    )
}

fn setup(s: &Studio, p: &Palette, w: f32, stamp: Stamp) -> El {
    let cfg = &s.record.settings;
    let u = p.scale;
    let mut row = el()
        .size(w, 36. * u)
        .role("group")
        .label("Audio input and take length");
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
    let device = s.record.selected().map_or_else(
        || super::device_name(&s.record),
        |i| format!("{} · {}", i + 1, s.record.devices[i].name),
    );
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
            .help(device)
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
    row
}
