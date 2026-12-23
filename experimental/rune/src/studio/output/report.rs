//! Completed tracked exports only. Keep delivered stereo levels distinct from
//! the engine's pre-clamp master warning and the currently edited mix.
use super::{Page, Palette, Product, Studio, WavDepth};
use crate::workspace_ui::{
    export_issues::{
        self as ui, ExportReportAction, ExportReportHost, ExportReportModel, MAX_MOUNTED,
        ReportCompletion, StemContext, StemMeasurement, StemResult,
    },
    progress_list::JobState,
    stereo_report::StereoMeasure,
};
use rizzdaw_rune::controller::export::StereoLevels;
use rune::{Cx, El};

// A zero channel is -inf dBFS, never an arbitrary meter floor. Convert before
// narrowing so even a sparse, very quiet nonzero RMS remains distinguishable.
fn dbfs(level: f64) -> f32 {
    (20. * level.log10()) as f32
}

fn channel_db(side: &str, value: f32) -> String {
    if value == f32::NEG_INFINITY {
        format!("{side} zero")
    } else {
        format!("{side}{value:+.1}")
    }
}

fn stereo(levels: StereoLevels) -> StereoMeasure {
    StereoMeasure {
        peak: levels.peak.map(|v| dbfs(v.into())),
        rms: levels.rms.map(dbfs),
        clipped: levels.clipped,
        // The engine supplies one aggregate pre-clamp warning, never L/R.
        pre_clamp_overload: None,
        pre_dither_zero: levels.peak.map(|v| v == 0.),
    }
}

// Keep one focusable row per stem. Its label is also the accessible name.
// Encoder-input overs survive in float WAVs, so only flag clipping for PCM.
fn channel_detail(m: StereoMeasure) -> String {
    let [left, right] = m.clipped;
    let zero = match m.pre_dither_zero {
        [true, false] => " · left zero pre-dither",
        [false, true] => " · right zero pre-dither",
        _ => "", // The existing measurement already names stereo silence.
    };
    format!("samples over 0 dBFS L{left} R{right}{zero}")
}

fn pcm_clipped(m: StereoMeasure, depth: WavDepth) -> bool {
    depth != WavDepth::Float32 && m.clipped != [0; 2]
}

fn measurement(m: StereoMeasure) -> StemMeasurement {
    if m.pre_dither_zero == [true; 2] {
        StemMeasurement::SilentPreDither
    } else {
        StemMeasurement::Measured {
            peak_dbfs: m.peak,
            rms_dbfs: m.rms,
        }
    }
}

// Delivered stereo summary: L/R peak and RMS after the engine output clamp,
// with per-channel encoder-input overs. The engine's pre-clamp master warning
// is a separate aggregate measurement and must never replace these channels.
fn master_text(
    product: Product,
    delivered: Option<StereoLevels>,
    pre_clamp: Option<(f32, u64)>,
) -> String {
    match (product, delivered) {
        (Product::Stems, _) => "Stems only · no master".to_owned(),
        (_, None) => "Master L/R peak and RMS unavailable".to_owned(),
        (_, Some(levels)) => {
            let m = stereo(levels);
            let silent = m.pre_dither_zero == [true; 2];
            let rms = if silent {
                "silent pre-dither".to_owned()
            } else {
                let [l, r] = m.rms;
                format!("RMS {} {} dBFS", channel_db("L", l), channel_db("R", r))
            };
            let peak = if silent {
                String::new()
            } else {
                let [l, r] = m.peak;
                format!(" · peak {} {} dBFS", channel_db("L", l), channel_db("R", r))
            };
            let overs = pre_clamp.map_or_else(
                || "Pre-clamp clipping unavailable".to_owned(),
                |(_, clipped)| format!("{clipped} clipped channel samples before output clamp"),
            );
            let channels = channel_detail(m);
            format!("Master {rms}{peak} · {overs} · after clamp: {channels}")
        }
    }
}

// The engine reports only one aggregate pre-clamp peak and clipped channel
// sample count across both channels. Label that limitation instead of
// fabricating a per-channel pre-clamp split.
fn pre_clamp_text(product: Product, pre_clamp: Option<(f32, u64)>) -> String {
    if product == Product::Stems {
        return "Pre-clamp master · stems only, no master rendered".to_owned();
    }
    match pre_clamp {
        None => "Pre-clamp master warning unavailable".to_owned(),
        Some((peak, clipped)) => {
            let peak = if peak > 0. {
                format!(
                    "pre-clamp sample peak {:+.2} dBFS (stereo max, before output clamp)",
                    20. * peak.log10()
                )
            } else {
                "pre-clamp sample peak silent (stereo max, before output clamp)".to_owned()
            };
            format!("Pre-clamp master · {peak} · {clipped} clipped channel samples")
        }
    }
}

fn delivery_text(product: Product, frames: Option<u64>, rate: u32, depth: WavDepth) -> String {
    let kind = match product {
        Product::Mix => "Master WAV only",
        Product::Stems => "Stems only (no master)",
        Product::Delivery => "Mix + stems",
    };
    let depth = match depth {
        WavDepth::Float32 => "32-bit float",
        WavDepth::Pcm24 => "24-bit PCM",
        WavDepth::Pcm16 => "16-bit PCM",
    };
    let frames = frames.map_or_else(
        || "frame count unavailable".to_owned(),
        |frames| format!("{frames} frames @ {rate} Hz"),
    );
    format!("{kind} · {frames} · stereo {depth} · levels measured before dither at encoder input")
}

fn model(s: &Studio) -> Option<ExportReportModel> {
    let out = &s.output;
    let tasks = out.tasks.model.as_ref()?;
    let job = tasks.jobs.first()?;
    let stamp = out.stamp.as_ref()?;
    if !matches!(job.state, JobState::Finished)
        || out.busy()
        || out.manual.is_some()
        || out.choosing
    {
        return None;
    }
    let current = stamp.matches(s);
    let page = out.tasks.report_page;
    let stems = out
        .progress
        .completed_stems()
        .unwrap_or_default()
        .iter()
        .enumerate()
        .skip(page * MAX_MOUNTED)
        .take(MAX_MOUNTED)
        .map(|(i, stem)| (i, stem, stereo(stem.levels)))
        .map(|(i, stem, m)| StemResult {
            key: i.to_string(),
            label: format!("{} · {}", stem.name, channel_detail(m)),
            measurement: measurement(m),
            // No inference about causes of silence from current mixer state.
            context: StemContext::Normal,
            clipped: pcm_clipped(m, stamp.depth),
            invalid_samples: None,
            track_index: if current {
                s.song
                    .doc()
                    .tracks()
                    .iter()
                    .position(|track| track.id() == stem.track)
            } else {
                None
            },
            is_return: false,
        })
        .collect();
    let master = out.progress.completed_master_stereo().map(stereo);
    Some(ExportReportModel {
        key: format!("{}-{page}", job.job_id),
        job: tasks.revision,
        revision: stamp.revision,
        completion: ReportCompletion::Complete,
        output_path: job.output_path.clone(),
        master_peak_dbfs: master.map(|m| m.peak),
        master_clipped: master.is_some_and(|m| pcm_clipped(m, stamp.depth)),
        stems,
        // The shared stale flag says a *newer export* exists. Those reports
        // retire at choose(). A changed mix instead gets a host warning below
        // and no navigation targets, even if it changed during rendering.
        stale: false,
    })
}

impl ExportReportHost for Studio {
    fn export_report_intent(&mut self, action: ExportReportAction) {
        let ExportReportAction::NavigateToTrack {
            report,
            stem,
            track_index,
            job,
            revision,
        } = action;
        if self.page != Page::Output || self.prompt.is_some() {
            return;
        }
        // Re-resolve at activation: a retained pointer or key event may arrive
        // after undo, selection changes, paging or even a new Studio session.
        let Some(current) = model(self) else { return };
        if current.key != report
            || current.job != job
            || current.revision != revision
            || !current
                .stems
                .iter()
                .any(|row| row.key == stem && row.track_index == Some(track_index))
            || !super::ready(self)
        {
            return;
        }
        let Some((start, _)) = super::range(self).and_then(|r| r.bounds(self.song.doc()).ok())
        else {
            return;
        };
        // Reveal the start of the rendered range without seeking playback,
        // changing the loop or modifying any mixer state.
        self.anchor = start.get();
        self.select_track(track_index);
        self.switch(Page::Arrange);
        self.reveal_track();
        let span = self.song.end / self.zoom as f32;
        self.left = (self.anchor as f32 - 0.1 * span).clamp(0., (self.song.end - span).max(0.));
    }
}

pub(super) fn view(s: &Studio, cx: &mut Cx<Studio>, p: &Palette, width: f32) -> Option<(El, f32)> {
    let report = model(s)?;
    let out = &s.output;
    let stamp = out.stamp.as_ref()?;
    let current = stamp.matches(s);
    let pre_clamp = out.progress.completed_master().map(|m| (m.peak, m.clipped));
    let delivered = out.progress.completed_master_stereo();
    let master = master_text(out.product, delivered, pre_clamp);
    let preclamp = pre_clamp_text(out.product, pre_clamp);
    let frames = delivered.map(|m| m.frames).or_else(|| {
        out.progress
            .completed_stems()
            .and_then(|files| files.first())
            .map(|stem| stem.levels.frames)
    });
    let delivery = delivery_text(out.product, frames, stamp.rate, stamp.depth);
    let files = out.progress.completed_stems();
    let stems = match (out.product, files) {
        (Product::Mix, _) => "Mix only · no stems".to_owned(),
        (_, None) => "Stem measurements unavailable".to_owned(),
        (_, Some(files)) => {
            let silent = files.iter().filter(|f| f.levels.silent()).count();
            let over = files.iter().filter(|f| f.levels.clipped != [0; 2]).count();
            format!(
                "{} stems · {silent} silent · {over} over 0 dBFS before encoding",
                files.len()
            )
        }
    };
    let status = if !current {
        "Stale report · mix or export settings changed · export again to refresh"
    } else if report.stems.iter().any(|row| row.track_index.is_some()) {
        "Export complete · click a stem or press Enter to inspect its track in Arrange"
    } else {
        "Export complete"
    };
    let missing =
        "Delivered levels before dither · invalid sample counts and silence causes unavailable";
    // Announce totals for the full set, not just the current page.
    let summary = format!("{status}. {master}. {preclamp}. {delivery}. {stems}. {missing}.");
    let line_width = width.max(960.);
    let face = ui::report_view(s, cx, s.direction().tokens(), &report, line_width).label(summary);
    let u = p.scale;
    let mut body = rune::col().gap(3.).w(width);
    let rows = [
        ("export-report-status", status, !current),
        (
            "export-report-master",
            master.as_str(),
            pre_clamp.is_some_and(|(_, clipped)| clipped > 0),
        ),
        (
            "export-report-preclamp",
            preclamp.as_str(),
            pre_clamp.is_some_and(|(_, clipped)| clipped > 0),
        ),
        ("export-report-delivery", delivery.as_str(), false),
        ("export-report-stems", stems.as_str(), false),
        ("export-report-missing", missing, false),
    ];
    let summary_rows = rows.len() as f32;
    for (key, text, warn) in rows {
        body = body.child(
            p.label(text, 12., 600., if warn { p.accent } else { p.dim })
                .key(key)
                .w(width)
                .truncate()
                .help(text.to_owned()),
        );
    }
    let mut height = summary_rows * (18. * u + 3.);
    let pages = files.unwrap_or_default().len().div_ceil(MAX_MOUNTED);
    if pages > 1 {
        let page = out.tasks.report_page;
        let mut pager = rune::row().gap(6. * u);
        for (key, label, target) in [
            ("report-prev", "Previous", page.saturating_sub(1)),
            ("report-next", "Next", (page + 1).min(pages - 1)),
        ] {
            let id = report.key.clone();
            pager = pager.child(
                p.control(key, label, 90., false, move |s| {
                    if s.page == Page::Output && model(s).is_some_and(|r| r.key == id) {
                        s.output.tasks.report_page = target;
                    }
                })
                .press_on_return()
                .disabled(target == page),
            );
        }
        body =
            body.child(pager.child(p.label(format!("{} / {pages}", page + 1), 12., 600., p.dim)));
        height += 32. * u + 3.;
    }
    let rows = (report.stems.len()
        + usize::from(report.master_peak_dbfs.is_some())
        + usize::from(report.output_path.is_some())) as f32
        * 22.
        + 16.;
    Some((
        body.child(rune::row().size(width, rows).scroll_x().child(face)),
        height + rows,
    ))
}

#[test]
fn a_zero_channel_and_a_quiet_tail_do_not_make_a_silent_stem() {
    let levels = StereoLevels {
        frames: 4,
        peak: [0., 1e-7],
        rms: [0., 5e-8],
        clipped: [0; 2],
    };
    let StemMeasurement::Measured {
        peak_dbfs,
        rms_dbfs,
    } = measurement(stereo(levels))
    else {
        panic!("missing stereo levels")
    };
    assert_eq!(peak_dbfs[0], f32::NEG_INFINITY);
    assert_eq!(rms_dbfs[0], f32::NEG_INFINITY);
    assert!((peak_dbfs[1] + 140.).abs() < 0.001);
    assert!((rms_dbfs[1] + 146.0206).abs() < 0.001);
    let detail = channel_detail(stereo(levels));
    assert!(detail.contains("left zero pre-dither"));
    assert!(!detail.contains("right zero"));
}

#[test]
fn encoder_overs_are_channel_counts_not_a_pre_clamp_peak_or_float_clipping() {
    let m = stereo(StereoLevels {
        frames: 4,
        peak: [2., 0.],
        rms: [1.5, 0.],
        clipped: [3, 0],
    });
    assert_eq!(m.pre_clamp_overload, None);
    assert!((m.peak[0] - 6.0206).abs() < 0.001);
    assert!(channel_detail(m).contains("samples over 0 dBFS L3 R0 · right zero pre-dither"));
    assert!(!pcm_clipped(m, WavDepth::Float32));
    assert!(pcm_clipped(m, WavDepth::Pcm24));
    assert!(pcm_clipped(m, WavDepth::Pcm16));
}

#[test]
fn master_summary_keeps_delivered_stereo_and_pre_clamp_aggregate_separate() {
    let levels = StereoLevels {
        frames: 4,
        peak: [1., 0.5],
        rms: [0.5, 0.25],
        clipped: [2, 0],
    };
    let text = master_text(Product::Delivery, Some(levels), Some((1.5, 3)));
    assert!(text.contains("Master RMS L-6.0 R-12.0 dBFS"), "{text}");
    assert!(text.contains("peak L+0.0 R-6.0 dBFS"), "{text}");
    assert!(
        text.contains("3 clipped channel samples before output clamp"),
        "{text}"
    );
    assert!(
        text.contains("after clamp: samples over 0 dBFS L2 R0"),
        "{text}"
    );
    assert_eq!(
        master_text(Product::Stems, Some(levels), Some((1.5, 3))),
        "Stems only · no master"
    );
    assert!(master_text(Product::Mix, None, None).contains("unavailable"));

    let silent = StereoLevels {
        frames: 4,
        peak: [0.; 2],
        rms: [0.; 2],
        clipped: [0; 2],
    };
    let silent_text = master_text(Product::Mix, Some(silent), Some((0., 0)));
    assert!(
        silent_text.contains("Master silent pre-dither"),
        "{silent_text}"
    );
    assert!(
        silent_text.contains("after clamp: samples over 0 dBFS L0 R0"),
        "{silent_text}"
    );
    assert!(!silent_text.contains("unavailable"), "{silent_text}");

    let one_sided = StereoLevels {
        frames: 4,
        peak: [0., 0.5],
        rms: [0., 0.25],
        clipped: [0, 0],
    };
    let one_sided_text = master_text(Product::Mix, Some(one_sided), Some((0.5, 0)));
    assert!(one_sided_text.contains("Master RMS L"), "{one_sided_text}");
    assert!(one_sided_text.contains("R-12.0 dBFS"), "{one_sided_text}");
    assert!(
        one_sided_text.contains("left zero pre-dither"),
        "{one_sided_text}"
    );
    assert!(one_sided_text.contains("peak L"), "{one_sided_text}");
    assert!(one_sided_text.contains("R-6.0 dBFS"), "{one_sided_text}");
    assert!(
        one_sided_text.contains("RMS L zero R-12.0 dBFS"),
        "{one_sided_text}"
    );
    assert!(
        one_sided_text.contains("peak L zero R-6.0 dBFS"),
        "{one_sided_text}"
    );
    assert!(!one_sided_text.contains("-inf"), "{one_sided_text}");
}

#[test]
fn pre_clamp_and_delivery_diagnostics_name_sources_and_units() {
    let pre = pre_clamp_text(Product::Mix, Some((1.5, 3)));
    assert!(pre.contains("pre-clamp sample peak +3.52 dBFS"), "{pre}");
    assert!(pre.contains("stereo max, before output clamp"), "{pre}");
    assert!(pre.contains("3 clipped channel samples"), "{pre}");
    let silent = pre_clamp_text(Product::Mix, Some((0., 0)));
    assert!(silent.contains("pre-clamp sample peak silent"), "{silent}");
    assert!(silent.contains("0 clipped channel samples"), "{silent}");
    assert!(pre_clamp_text(Product::Mix, None).contains("unavailable"));
    assert!(pre_clamp_text(Product::Stems, None).contains("stems only"));

    let pcm = delivery_text(Product::Delivery, Some(6000), 48_000, WavDepth::Pcm16);
    assert!(pcm.contains("Mix + stems"), "{pcm}");
    assert!(pcm.contains("6000 frames @ 48000 Hz"), "{pcm}");
    assert!(pcm.contains("stereo 16-bit PCM"), "{pcm}");
    assert!(pcm.contains("before dither"), "{pcm}");
    let missing = delivery_text(Product::Stems, None, 44_100, WavDepth::Float32);
    assert!(missing.contains("Stems only (no master)"), "{missing}");
    assert!(missing.contains("frame count unavailable"), "{missing}");
    assert!(missing.contains("stereo 32-bit float"), "{missing}");
}
