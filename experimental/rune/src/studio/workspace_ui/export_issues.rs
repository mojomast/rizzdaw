//! Compact reusable export issue list (UIW175–184): reports measured silent
//! stems after export publication. Passive like `cue_meter::compact` — no
//! Cx, no host owner, no new host state model required: the host supplies
//! the complete model per refresh and the view renders exactly that.
//! Truth is three-valued-plus: pending (job in flight) vs no report
//! (completed without measurement) vs measured zero pre-dither vs measured
//! silent stems — never conflated. No automatic unmute, no assumed reason
//! for silence: the list names files, nothing more.

use crate::design::{CAPTION, Tokens};
use rune::{col, row, text, El};

#[derive(Clone, Debug, PartialEq)]
pub enum ExportIssueState {
    /// Job in flight — no results exist yet, nothing is implied.
    Pending,
    /// Job completed but no silent-stem measurement was reported.
    NoReport,
    /// Measurement completed: zero silent stems pre-dither. Explicitly
    /// distinct from NoReport — the measurement happened and was clean.
    CleanZero,
    /// Measured silent stems pre-dither — exact filenames as reported.
    Silent(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportIssueModel {
    pub key: String,
    /// Job generation — replacement retires prior results. The host
    /// supplies only the current job's state; the view holds nothing.
    pub job: u64,
    pub state: ExportIssueState,
    /// Optional master clip warning rendered side-by-side with the count.
    pub master_clipped: bool,
    /// Host-controlled expansion: when false only the compact count line
    /// renders; when true filenames mount bounded (MAX_MOUNTED + overflow).
    pub expanded: bool,
    pub revision: u64,
}

pub const MAX_MOUNTED: usize = 8;

/// Unicode-safe truncation to `max_chars` with an ellipsis marker.
fn fit(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

pub fn view(t: Tokens, model: &ExportIssueModel, width: f32) -> El {
    let key = format!("wui-exi-{}", model.key);
    let mut root = col()
        .key(key.clone())
        .role("group")
        .w(width)
        .label(format!("export issues, job {}", model.job));

    match &model.state {
        ExportIssueState::Pending => {
            root.child(
                text("measuring…".to_owned())
                    .font(CAPTION)
                    .color(t.secondary)
                    .key(format!("{key}-pending")),
            )
        }
        ExportIssueState::NoReport => {
            root.child(
                text("no measurement reported".to_owned())
                    .font(CAPTION)
                    .color(t.secondary)
                    .key(format!("{key}-noreport")),
            )
        }
        ExportIssueState::CleanZero => {
            root.child(
                text("no silent stems — measured pre-dither".to_owned())
                    .font(CAPTION)
                    .color(t.secondary)
                    .key(format!("{key}-clean")),
            )
        }
        ExportIssueState::Silent(names) => {
            // Compact count line, side-by-side master clip warning.
            let count = names.len();
            let mut count_row = row()
                .key(format!("{key}-count-row"))
                .w(width)
                .gap(8.0)
                .child(
                    text(format!(
                        "{count} silent stem{} — measured pre-dither",
                        if count == 1 { "" } else { "s" }
                    ))
                    .font(CAPTION)
                    .color(t.text)
                    .key(format!("{key}-count")),
                );
            if model.master_clipped {
                count_row = count_row.child(
                    text("master clipped".to_owned())
                        .font(CAPTION)
                        .color(t.danger)
                        .key(format!("{key}-master-clip")),
                );
            }
            root = root.child(count_row);

            if model.expanded {
                // Width-proportional truncation budget: caption glyphs
                // average ~7px at 12pt — conservative per-width char cap.
                let max_chars = ((width - 16.0) / 7.0).max(8.0) as usize;
                for (i, name) in names.iter().take(MAX_MOUNTED).enumerate() {
                    let shown = fit(name, max_chars);
                    let truncated = shown != *name;
                    root = root.child(
                        text(shown)
                            .font(CAPTION)
                            .color(t.secondary)
                            // Full text ALWAYS in the accessible label —
                            // revealed on focus even when visually truncated.
                            .label(if truncated {
                                format!("silent stem: {name} (truncated — focus reads full name)")
                            } else {
                                format!("silent stem: {name}")
                            })
                            .focusable(true)
                            .key(format!("{key}-name-{i}")),
                    );
                }
                if count > MAX_MOUNTED {
                    // Bounded overflow help: first few hidden names plus the
                    // exact remaining count — never the full unbounded list.
                    let hidden: Vec<&str> = names
                        .iter()
                        .skip(MAX_MOUNTED)
                        .take(4)
                        .map(String::as_str)
                        .collect();
                    let rest = count - MAX_MOUNTED - hidden.len();
                    let help = if rest > 0 {
                        format!("hidden: {} … and {rest} more", hidden.join(", "))
                    } else {
                        format!("hidden: {}", hidden.join(", "))
                    };
                    root = root.child(
                        text(format!("+{} more", count - MAX_MOUNTED))
                            .font(CAPTION)
                            .color(t.secondary)
                            .help(help)
                            .key(format!("{key}-overflow")),
                    );
                }
            }
            root
        }
    }
}

// ---- UIW277–288 Studio Output export report ----
// Stem-level result report. Passive model truth per refresh; interactive
// navigation intents carry job + revision so stale reports retire instead
// of navigating a replaced export. No filesystem, recorder or scheduler —
// measurements are host-supplied or honestly absent.

use rune::{Cx, Key};

/// 278/280/282: measurement truth — missing vs measured-silent vs
/// quiet-tail vs fully measured, never conflated. Post-fader stereo
/// peak/RMS in dBFS when given.
#[derive(Clone, Debug, PartialEq)]
pub enum StemMeasurement {
    /// No measurement was reported for this stem — NOT silence.
    Missing,
    /// Measured silence pre-dither (280): the measurement happened and
    /// the pre-dither signal was exactly zero.
    SilentPreDither,
    /// Measured below the silence floor but not zero — quiet tail, exact
    /// values, never rounded into "silent".
    QuietTail { peak_dbfs: f32, rms_dbfs: f32 },
    /// Post-fader stereo measurement: [left, right] peak and RMS in dBFS.
    Measured { peak_dbfs: [f32; 2], rms_dbfs: [f32; 2] },
}

/// 279: controller-supplied context — WHY a stem may be silent. The view
/// never guesses; it renders exactly the supplied context.
#[derive(Clone, Debug, PartialEq)]
pub enum StemContext {
    Normal,
    Muted,
    Soloed,
    /// Keyed/ducked only — passes signal only when the key is active.
    KeyOnly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StemResult {
    pub key: String,
    pub label: String,
    pub measurement: StemMeasurement,
    pub context: StemContext,
    /// 283: reported clipping / invalid samples — only when reported.
    pub clipped: bool,
    pub invalid_samples: Option<u64>,
    /// 281: navigation target identity supplied by the controller.
    pub track_index: Option<usize>,
    /// True for return-channel stems (288 fixture uses 2 returns).
    pub is_return: bool,
}

/// Fallback: cancelled vs incomplete — never conflated with clean.
#[derive(Clone, Debug, PartialEq)]
pub enum ReportCompletion {
    Complete,
    /// User cancelled — guidance is about re-exporting, not fixing.
    Cancelled,
    /// Finished partially — guidance is about what is missing.
    Incomplete { missing: Vec<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportReportModel {
    pub key: String,
    pub job: u64,
    /// 277: master result kept distinct from individual stems.
    pub master_peak_dbfs: Option<[f32; 2]>,
    pub master_clipped: bool,
    pub stems: Vec<StemResult>,
    pub completion: ReportCompletion,
    /// Fallback: full output path — truncated visually, complete in the
    /// accessible label so two same-named export dirs never conflate.
    pub output_path: Option<String>,
    /// 286: stale report identity — actions disable when the host marks
    /// the report superseded.
    pub stale: bool,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExportReportAction {
    /// 281: navigate to the issue's track and range — exact identity.
    NavigateToTrack { report: String, stem: String, track_index: usize, job: u64, revision: u64 },
}

pub trait ExportReportHost {
    fn export_report_intent(&mut self, _action: ExportReportAction) {}
}

fn context_text(ctx: &StemContext) -> &'static str {
    match ctx {
        StemContext::Normal => "",
        StemContext::Muted => " · muted",
        StemContext::Soloed => " · soloed",
        StemContext::KeyOnly => " · key-only",
    }
}

fn value_dbfs(value: f32) -> String {
    if value == f32::NEG_INFINITY {
        "zero pre-dither".to_owned()
    } else if value.is_finite() {
        format!("{value:+.1}")
    } else {
        "—".to_owned()
    }
}

fn channel_dbfs(side: &str, value: f32) -> String {
    if value == f32::NEG_INFINITY {
        format!("{side} zero pre-dither")
    } else {
        format!("{side}{}", value_dbfs(value))
    }
}

fn measurement_text(m: &StemMeasurement) -> String {
    match m {
        StemMeasurement::Missing => "no measurement".to_owned(),
        StemMeasurement::SilentPreDither => "silent pre-dither".to_owned(),
        StemMeasurement::QuietTail { peak_dbfs, rms_dbfs } => {
            format!("quiet tail — peak {peak_dbfs:.1} dBFS, RMS {rms_dbfs:.1} dBFS")
        }
        StemMeasurement::Measured { peak_dbfs, rms_dbfs } => {
            format!(
                "peak {} {} dBFS · RMS {} {} dBFS",
                channel_dbfs("L", peak_dbfs[0]),
                channel_dbfs("R", peak_dbfs[1]),
                channel_dbfs("L", rms_dbfs[0]),
                channel_dbfs("R", rms_dbfs[1]),
            )
        }
    }
}

pub fn report_view<S: ExportReportHost + 'static>(
    s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &ExportReportModel,
    width: f32,
) -> El {
    let _ = s;
    let key = format!("wui-exr-{}", model.key);
    let revision = model.revision;
    let job = model.job;
    let rkey = model.key.clone();

    let completion_text = match &model.completion {
        ReportCompletion::Complete => "complete".to_owned(),
        ReportCompletion::Cancelled => "cancelled — re-export to produce the full delivery".to_owned(),
        ReportCompletion::Incomplete { missing } => {
            format!("incomplete — {} stems missing: {}", missing.len(), missing.join(", "))
        }
    };
    let silent_count = model.stems.iter().filter(|x| matches!(x.measurement, StemMeasurement::SilentPreDither)).count();
    let clipped_count = model.stems.iter().filter(|x| x.clipped).count() + usize::from(model.master_clipped);

    let mut root = col()
        .key(key.clone())
        .role("group")
        .w(width)
        .focusable(true)
        .label(format!(
            "export report job {} — {}, {} stems, {} silent, {} clipped{}",
            model.job, completion_text, model.stems.len(), silent_count, clipped_count,
            if model.stale { ", stale report" } else { "" },
        ))
        .gap(2.0);

    // Completion guidance first — cancelled vs incomplete distinct.
    if !matches!(model.completion, ReportCompletion::Complete) {
        root = root.child(
            text(completion_text.clone())
                .font(CAPTION)
                .color(t.danger)
                .key(format!("{key}-completion")),
        );
    }
    if model.stale {
        root = root.child(
            text("stale report — a newer export exists".to_owned())
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-stalemark")),
        );
    }

    // 277: master summary distinct from stems.
    if let Some(peak) = model.master_peak_dbfs {
        let clip = if model.master_clipped { " · CLIPPED" } else { "" };
        let accessible_clip = if model.master_clipped { ", clipped" } else { "" };
        let both_zero = peak == [f32::NEG_INFINITY; 2];
        let shown = if both_zero {
            format!("master — silent pre-dither · both channels exactly zero before dither{clip}")
        } else {
            format!(
                "master — peak {} {} dBFS{clip}",
                channel_dbfs("L", peak[0]),
                channel_dbfs("R", peak[1]),
            )
        };
        let accessible = if both_zero {
            format!(
                "master stereo silent pre-dither — both channels exactly zero before dither, not missing{accessible_clip}"
            )
        } else {
            format!(
                "master stereo peak left {} right {} dBFS{accessible_clip}",
                value_dbfs(peak[0]),
                value_dbfs(peak[1]),
            )
        };
        root = root.child(
            text(shown)
                .font(CAPTION)
                .color(if model.master_clipped { t.danger } else { t.text })
                .label(accessible)
                .key(format!("{key}-master")),
        );
    }

    // Fallback: output path — truncated visually, full in label.
    if let Some(path) = &model.output_path {
        root = root.child(
            text(super::recovery_review::fit_path(path, 38))
                .font(CAPTION)
                .color(t.secondary)
                .label(format!("output path {path}"))
                .key(format!("{key}-outpath")),
        );
    }

    // Stem rows — bounded mounting with honest overflow, same contract as
    // the compact list.
    let mounted = model.stems.len().min(MAX_MOUNTED);
    for stem in model.stems.iter().take(mounted) {
        let mut line = format!(
            "{}{} — {}",
            stem.label,
            context_text(&stem.context),
            measurement_text(&stem.measurement),
        );
        if stem.clipped {
            line.push_str(" · CLIPPED");
        }
        if let Some(inv) = stem.invalid_samples {
            line.push_str(&format!(" · {inv} invalid samples"));
        }
        if stem.is_return {
            line.push_str(" (return)");
        }
        let mut rowkey = row()
            .key(format!("{key}-stem-{}", stem.key))
            .role("listitem")
            .focusable(true)
            .label(format!("{} — {}{}", stem.label, measurement_text(&stem.measurement), context_text(&stem.context)))
            .child(text(line).font(CAPTION).color(if stem.clipped { t.danger } else { t.text }).key(format!("{key}-stem-{}-text", stem.key)));
        // 281/286: actionable navigation — disabled on stale reports.
        if let (Some(ti), false) = (stem.track_index, model.stale) {
            let rk = rkey.clone();
            let rk2 = rkey.clone();
            let sk = stem.key.clone();
            let sk2 = stem.key.clone();
            rowkey = rowkey
                .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                    s.export_report_intent(ExportReportAction::NavigateToTrack {
                        report: rk.clone(), stem: sk.clone(), track_index: ti, job, revision,
                    });
                })
                .on_key(move |s: &mut S, ev, _tx| {
                    if ev.key == Key::Enter {
                        s.export_report_intent(ExportReportAction::NavigateToTrack {
                            report: rk2.clone(), stem: sk2.clone(), track_index: ti, job, revision,
                        });
                        true
                    } else { false }
                });
        }
        root = root.child(rowkey);
    }
    if model.stems.len() > mounted {
        root = root.child(
            text(format!("+{} more stems", model.stems.len() - mounted))
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-overflow")),
        );
    }
    root
}

// Measured adapter example (UIW288): Studio Output 17-track export with 2
// returns — master distinct, stems measured post-fader, silent stems carry
// controller-supplied context (muted/key-only), quiet tail exact:
//
//   export_issues::report_view(s, cx, t, &ExportReportModel {
//       key: format!("exr-{job}"), job,
//       master_peak_dbfs: result.master_peak(),
//       master_clipped: result.master_clipped(),
//       stems: result.stems().map(|st| StemResult {
//           key: st.track_key(), label: st.track_name(),
//           measurement: st.measurement(),     // exact four-valued truth
//           context: st.controller_context(),  // muted/soloed/key-only
//           clipped: st.clipped(), invalid_samples: st.invalid_count(),
//           track_index: Some(st.index()), is_return: st.is_return(),
//       }).collect(),
//       completion: result.completion(), output_path: result.path(),
//       stale: result.superseded(), revision: result.revision,
//   }, 480.0)

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_zero_channel_is_named_and_finite_format_stays_exact() {
        let finite = StemMeasurement::Measured {
            peak_dbfs: [-6.2, -6.8],
            rms_dbfs: [-18.1, -18.4],
        };
        assert_eq!(
            measurement_text(&finite),
            "peak L-6.2 R-6.8 dBFS · RMS L-18.1 R-18.4 dBFS"
        );
        let one = StemMeasurement::Measured {
            peak_dbfs: [f32::NEG_INFINITY, -9.8],
            rms_dbfs: [f32::NEG_INFINITY, -22.0],
        };
        let text = measurement_text(&one);
        assert!(text.contains("peak L zero pre-dither R-9.8 dBFS"), "{text}");
        assert!(text.contains("RMS L zero pre-dither R-22.0 dBFS"), "{text}");
        assert_ne!(
            measurement_text(&StemMeasurement::Missing),
            measurement_text(&StemMeasurement::SilentPreDither)
        );
    }
}
