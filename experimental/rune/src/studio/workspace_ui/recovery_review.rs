//! Compact non-modal recovery and portability review (UIW217–228), composed
//! from the established issue-list/focus patterns. The host owns every
//! filesystem fact, recovery decision and trust judgment — the view renders
//! supplied rows with stable IDs and emits typed intents. Missing values
//! are explicit, never blank; unverified candidates never render as
//! verified; destructive confirmation is armed per (project, revision) and
//! retires on swap.

use crate::design::{CAPTION, Tokens};
use rune::{Cx, El, Key, col, row, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    MissingRecording,
    GeneratedBacking,
    MissingTrustedPlugin,
    IncompatibleBus,
    /// 291: the file EXISTS but content differs from what the project
    /// recorded — explicitly distinct from audio that is simply gone.
    ChangedFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateTrust {
    VerifiedReplacement,
    Unverified,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecoveryIssue {
    /// Stable row identity — cursor retention keys on this, never position.
    pub row_id: String,
    pub kind: IssueKind,
    pub label: String,
    pub path: Option<String>,
    pub size_bytes: Option<u64>,
    /// Host-formatted timestamp; None renders explicit "unknown".
    pub modified: Option<String>,
    /// Observation source — e.g. "project reference", "media scan".
    pub source: String,
    pub candidate: Option<(String, CandidateTrust)>,
    /// False rows render stale/unavailable distinctly — actions disabled.
    pub available: bool,
    /// 294: located outside the project folder — portability-relevant,
    /// distinct from both missing and unverified.
    pub external: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecoveryReviewModel<Id = u64> {
    pub key: String,
    pub project_path: String,
    /// Only ordered counters support generation arithmetic. Welcome supplies
    /// opaque content IDs instead, which cannot enter the counter view.
    pub saved_generation: Id,
    pub recovery_generation: Id,
    /// Unsaved time in seconds — None means unknown, never fabricated.
    pub unsaved_secs: Option<u64>,
    pub issues: Vec<RecoveryIssue>,
    /// 293: a scan/repair is in flight — actions retire behind busy truth
    /// and cancel is the only interaction offered.
    pub busy: bool,
    /// 292: host can rescan — the control is only offered when true.
    pub rescan_available: bool,
    /// 297: host clock uncertainty — timestamps render as approximate,
    /// never as false precision.
    pub clock_uncertain: bool,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecoveryAction {
    OpenCopy {
        key: String,
        row_id: String,
        revision: u64,
    },
    Locate {
        key: String,
        row_id: String,
        revision: u64,
    },
    KeepOriginal {
        key: String,
        row_id: String,
        revision: u64,
    },
    /// 292: rescan for recoverable media — revision-carrying.
    Rescan { key: String, revision: u64 },
    /// 293: cancel the in-flight scan/repair.
    Cancel { key: String, revision: u64 },
}

#[derive(Clone, Debug, Default)]
pub struct RecoveryReviewUi {
    /// Keyboard cursor — stable row ID, retained across filtering (UIW225).
    pub cursor: Option<String>,
}

pub trait RecoveryReviewHost {
    fn recovery_review_ui(&self) -> &RecoveryReviewUi;
    fn recovery_review_ui_mut(&mut self) -> &mut RecoveryReviewUi;
    fn recovery_review_intent(&mut self, _action: RecoveryAction) {}
}

/// Path truncation retaining distinguishing segments (UIW219): keep the
/// first volume/root segment and the final two segments; middle collapses
/// to an ellipsis. Full text always in the accessible label.
pub fn fit_path(path: &str, max_chars: usize) -> String {
    if path.chars().count() <= max_chars {
        return path.to_owned();
    }
    let segs: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    if segs.len() <= 2 {
        // No distinguishing structure — tail-truncate Unicode-safe.
        let keep = max_chars.saturating_sub(1);
        let mut out: String = path.chars().take(keep).collect();
        out.push('…');
        return out;
    }
    // Retain the first TWO segments — the volume/root pair is what
    // distinguishes identical basenames across volumes (fallback); eliding
    // it collapses "/Volumes/music/…" and "/Volumes/backup/…" together.
    let head = if segs.len() >= 4 {
        format!("{}/{}", segs[0], segs[1])
    } else {
        segs[0].to_owned()
    };
    let last2: Vec<&str> = segs.iter().rev().take(2).rev().copied().collect();
    let tail = last2.join("/");
    let candidate = format!("{head}/…/{tail}");
    if candidate.chars().count() <= max_chars {
        candidate
    } else {
        // Even the compressed form overflows — keep the distinguishing tail.
        let keep = max_chars.saturating_sub(2);
        let mut out: String = tail
            .chars()
            .rev()
            .take(keep)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        out.insert(0, '…');
        out.chars().take(max_chars).collect()
    }
}

fn kind_label(kind: IssueKind) -> &'static str {
    match kind {
        IssueKind::MissingRecording => "missing recording",
        IssueKind::GeneratedBacking => "generated backing",
        IssueKind::MissingTrustedPlugin => "missing trusted plugin",
        IssueKind::IncompatibleBus => "incompatible bus",
        IssueKind::ChangedFile => "changed file",
    }
}

pub fn view<S: RecoveryReviewHost + 'static>(
    s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &RecoveryReviewModel,
    width: f32,
) -> El {
    let saved = model.saved_generation;
    let recovery = model.recovery_generation;
    let gap = recovery.abs_diff(saved);
    let unit = if gap == 1 {
        "generation"
    } else {
        "generations"
    };
    let explanation = match recovery.cmp(&saved) {
        std::cmp::Ordering::Greater => format!("checkpoint is {gap} {unit} newer"),
        std::cmp::Ordering::Equal => "checkpoint matches the last save".to_owned(),
        std::cmp::Ordering::Less => {
            format!("save is {gap} {unit} newer — recovery would lose saved work")
        }
    };
    let identity = format!("saved gen {saved} · recovery gen {recovery} · {explanation}");
    let broken = model
        .issues
        .iter()
        .filter(|i| matches!(i.kind, IssueKind::MissingRecording | IssueKind::ChangedFile))
        .count();
    let external = model.issues.iter().filter(|i| i.external).count();
    let summary = (broken > 0 || external > 0).then(|| {
        format!("{broken} broken links · {external} external paths — collect media for portability")
    });
    render(s, t, model, width, identity, &model.issues, summary)
}

/// A bounded folder check is not a complete project scan. Welcome owns the
/// totals across all pages, including skipped links and rows past its cap.
pub fn checkpoint_page<S: RecoveryReviewHost + 'static>(
    s: &S,
    t: Tokens,
    model: &RecoveryReviewModel<String>,
    width: f32,
    page: std::ops::Range<usize>,
) -> El {
    // Opaque file IDs are diagnostic details, not ordered revisions. Welcome
    // provides them in the modification-time tooltip for troubleshooting.
    let identity =
        "Open checkpoint to inspect the edits. Use Save As to keep them separately.".to_owned();
    let rows = model.issues.get(page).unwrap_or_default();
    render(s, t, model, width, identity, rows, None)
}

fn render<S: RecoveryReviewHost + 'static, Id>(
    s: &S,
    t: Tokens,
    model: &RecoveryReviewModel<Id>,
    width: f32,
    identity: String,
    issues: &[RecoveryIssue],
    summary: Option<String>,
) -> El {
    let key = format!("wui-rec-{}", model.key);
    let revision = model.revision;
    let max_chars = ((width - 24.0) / 7.0).max(12.0) as usize;

    let mut root = col()
        .key(key.clone())
        .role("group")
        .w(width)
        .focusable(true)
        .label(format!("recovery review for {}", model.project_path));

    // Generation identity + unsaved time (UIW217).
    let unsaved = match model.unsaved_secs {
        Some(secs) => format!("{secs} s unsaved"),
        None => "unsaved time unknown".to_owned(),
    };
    let description = format!("{identity} · {unsaved}");
    root = root.child(
        text(description.clone())
            .font(CAPTION)
            .w(width)
            .wrap()
            .color(t.text)
            .label(description)
            .key(format!("{key}-gens")),
    );
    // 297: clock uncertainty — chronology is approximate, never false precision.
    if model.clock_uncertain {
        root = root.child(
            text("clock uncertain — timestamps approximate".to_owned())
                .font(CAPTION)
                .w(width)
                .wrap()
                .color(t.secondary)
                .key(format!("{key}-clockunc")),
        );
    }
    // 295: broken-link / portability summary — exact counts.
    if let Some(summary) = summary {
        root = root.child(
            text(summary)
                .font(CAPTION)
                .w(width)
                .wrap()
                .color(t.secondary)
                .key(format!("{key}-portsummary")),
        );
    }
    // 293: busy truth + cancel; 292: rescan.
    if model.busy {
        let mk = model.key.clone();
        let mk2 = model.key.clone();
        root = root.child(
            row()
                .key(format!("{key}-cancel"))
                .role("button")
                .focusable(true)
                .label("cancel the in-flight scan")
                .child(text("scanning… cancel").font(CAPTION).color(t.danger))
                .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                    s.recovery_review_intent(RecoveryAction::Cancel {
                        key: mk.clone(),
                        revision,
                    });
                })
                .on_key(move |s: &mut S, ev, _tx| {
                    if ev.key == Key::Enter {
                        s.recovery_review_intent(RecoveryAction::Cancel {
                            key: mk2.clone(),
                            revision,
                        });
                        true
                    } else {
                        false
                    }
                }),
        );
    } else if model.rescan_available {
        let mk = model.key.clone();
        let mk2 = model.key.clone();
        root = root.child(
            row()
                .key(format!("{key}-rescan"))
                .role("button")
                .focusable(true)
                .label("rescan for recoverable media")
                .child(text("rescan").font(CAPTION).color(t.accent))
                .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                    s.recovery_review_intent(RecoveryAction::Rescan {
                        key: mk.clone(),
                        revision,
                    });
                })
                .on_key(move |s: &mut S, ev, _tx| {
                    if ev.key == Key::Enter {
                        s.recovery_review_intent(RecoveryAction::Rescan {
                            key: mk2.clone(),
                            revision,
                        });
                        true
                    } else {
                        false
                    }
                }),
        );
    }
    // Project path — truncated with distinguishing segments, full accessible.
    root = root.child(
        text(fit_path(&model.project_path, max_chars))
            .font(CAPTION)
            .w(width)
            .truncate()
            .help(model.project_path.clone())
            .color(t.secondary)
            .label(format!("project: {}", model.project_path))
            .key(format!("{key}-path")),
    );

    // Keyboard cursor navigation — focus-scoped.
    let visible: Vec<String> = issues.iter().take(16).map(|i| i.row_id.clone()).collect();
    root = root.on_key(move |s: &mut S, ev, _tx| {
        let dir = match ev.key {
            Key::Up => Some(-1i32),
            Key::Down => Some(1),
            _ => None,
        };
        if let Some(d) = dir {
            if visible.is_empty() {
                return true;
            }
            let cur = s.recovery_review_ui().cursor.clone();
            let idx = cur
                .as_deref()
                .and_then(|c| visible.iter().position(|r| r == c));
            let next = match idx {
                Some(i) => ((i as i32 + d).rem_euclid(visible.len() as i32)) as usize,
                None => 0,
            };
            s.recovery_review_ui_mut().cursor = Some(visible[next].clone());
            true
        } else {
            false
        }
    });

    if issues.is_empty() && !model.busy {
        root = root.child(
            text("No issues listed".to_owned())
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-empty")),
        );
        return root;
    }

    let cursor = s.recovery_review_ui().cursor.clone();
    for issue in issues.iter().take(16) {
        let rowkey = format!("{key}-row-{}", issue.row_id);
        let selected = cursor.as_deref() == Some(issue.row_id.as_str());
        let mut r = col()
            .key(rowkey.clone())
            .w(width)
            .gap(3.0)
            .focusable(true)
            .role("listitem")
            .label(format!(
                "{}: {}{}",
                kind_label(issue.kind),
                issue.label,
                if issue.available && !model.busy {
                    ""
                } else {
                    " (unavailable)"
                }
            ));
        if selected {
            r = r.fill(t.accent.alpha(0.12));
        }
        // Kind + label + path compare facts: timestamp, size, source —
        // missing values explicit (UIW218).
        let path_text = match &issue.path {
            Some(p) => fit_path(p, max_chars),
            None => "path unknown".to_owned(),
        };
        let size_text = match issue.size_bytes {
            Some(b) => format!("{} B", b),
            None => "size unknown".to_owned(),
        };
        let time_text = match &issue.modified {
            Some(m) => m.clone(),
            None => "timestamp unknown".to_owned(),
        };
        let mut facts = col().w(width).key(format!("{rowkey}-facts"));
        facts = facts.child(
            text(format!("{} — {}", kind_label(issue.kind), issue.label))
                .font(CAPTION)
                .w(width)
                .truncate()
                .color(if issue.available { t.text } else { t.secondary })
                .key(format!("{rowkey}-title")),
        );
        facts = facts.child(
            text(path_text)
                .font(CAPTION)
                .w(width)
                .truncate()
                .color(t.secondary)
                .label(match &issue.path {
                    Some(p) => format!("full path: {p}"),
                    None => "path unknown".to_owned(),
                })
                .key(format!("{rowkey}-path")),
        );
        facts = facts.child(
            text(format!(
                "{time_text} · {size_text} · via {}{}",
                issue.source,
                if issue.external { " · external" } else { "" }
            ))
            .font(CAPTION)
            .w(width)
            .wrap_anywhere()
            .color(t.secondary)
            .key(format!("{rowkey}-meta")),
        );
        // Candidate trust — verified vs unverified NEVER conflated (UIW222).
        if let Some((cand, trust)) = &issue.candidate {
            let trust_text = match trust {
                CandidateTrust::VerifiedReplacement => "verified replacement",
                CandidateTrust::Unverified => "unverified candidate",
            };
            facts = facts.child(
                text(format!("{trust_text}: {}", fit_path(cand, max_chars)))
                    .font(CAPTION)
                    .w(width)
                    .truncate()
                    .color(match trust {
                        CandidateTrust::VerifiedReplacement => t.accent,
                        CandidateTrust::Unverified => t.danger,
                    })
                    .label(format!("{trust_text}: {cand}"))
                    .key(format!("{rowkey}-candidate")),
            );
            // 296: copy-only repair — the candidate is copied INTO the
            // project; the original source is never modified in place.
            facts = facts.child(
                text(match trust {
                    CandidateTrust::VerifiedReplacement => {
                        "repair copies into project — source untouched"
                    }
                    CandidateTrust::Unverified => "verify before repair — source untouched",
                })
                .w(width)
                .wrap()
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{rowkey}-copyonly")),
            );
        }
        r = r.child(facts);

        // Actionable intents — only on available rows (UIW223).
        if issue.available && !model.busy {
            let mut actions = row().w(width).gap(10.);
            for (action, tag, label, consequence) in [
                // 290: each action names its exact consequence — no bare
                // verbs that could mean either copy.
                (
                    "open",
                    "open-copy",
                    "Open copy",
                    "opens the restore copy — the original project stays untouched",
                ),
                (
                    "locate",
                    "locate",
                    "Locate",
                    "browse for the missing file — nothing is copied yet",
                ),
                (
                    "keep",
                    "keep-original",
                    "Keep original",
                    "keeps the original and discards the recovery copy",
                ),
            ] {
                let rid = issue.row_id.clone();
                let rid2 = issue.row_id.clone();
                let mkey = model.key.clone();
                let mkey2 = model.key.clone();
                let make = move |s: &mut S| {
                    let act = match action {
                        "open" => RecoveryAction::OpenCopy {
                            key: mkey.clone(),
                            row_id: rid.clone(),
                            revision,
                        },
                        "locate" => RecoveryAction::Locate {
                            key: mkey.clone(),
                            row_id: rid.clone(),
                            revision,
                        },
                        _ => RecoveryAction::KeepOriginal {
                            key: mkey.clone(),
                            row_id: rid.clone(),
                            revision,
                        },
                    };
                    s.recovery_review_intent(act);
                };
                let make2 = move |s: &mut S| {
                    let act = match action {
                        "open" => RecoveryAction::OpenCopy {
                            key: mkey2.clone(),
                            row_id: rid2.clone(),
                            revision,
                        },
                        "locate" => RecoveryAction::Locate {
                            key: mkey2.clone(),
                            row_id: rid2.clone(),
                            revision,
                        },
                        _ => RecoveryAction::KeepOriginal {
                            key: mkey2.clone(),
                            row_id: rid2.clone(),
                            revision,
                        },
                    };
                    s.recovery_review_intent(act);
                };
                actions = actions.child(
                    row()
                        .key(format!("{rowkey}-{tag}"))
                        .role("button")
                        .focusable(true)
                        .label(format!("{label} for {} — {consequence}", issue.label))
                        .child(text(label.to_owned()).font(CAPTION))
                        .on_press(move |s: &mut S, _tx: &mut rune::Tx| make(s))
                        .on_key(move |s: &mut S, ev, _tx| {
                            if ev.key == Key::Enter {
                                make2(s);
                                true
                            } else {
                                false
                            }
                        }),
                );
            }
            r = r.child(actions);
        }
        root = root.child(r);
    }
    root
}

// Consumer adapter example (UIW228) — Studio recovery/portability review:
//
//   let model = RecoveryReviewModel {
//       key: format!("rec-{}", project.id),
//       project_path: project.path.display().to_string(),
//       saved_generation: project.saved_gen, recovery_generation: recovery.gen,
//       unsaved_secs: recovery.unsaved_duration().map(|d| d.as_secs()),
//       issues: recovery.issues().map(classify_issue).collect(),
//       busy: false, rescan_available: false, clock_uncertain: false,
//       revision: recovery.revision,
//   };
//   recovery_review::view(s, cx, tokens, &model, 480.0)
//
// Mixed stale/available rows: rows for files whose backing vanished AFTER
// the scan set `available: false` — they render greyed with actions
// disabled, never disappearing silently mid-review. Confirmation armed per
// (project, revision) must be re-armed by the host on any swap (UIW224):
// the intents carry revision and the host refuses mismatches.

// ---- UIW300 integration example (ordered generations + Relink) ----
//
// For opaque hash prefixes use RecoveryReviewModel<String> and checkpoint_page
// as in Welcome. Only use view with actual monotonic generation counters:
//
//   recovery_review::view(s, cx, t, &RecoveryReviewModel {
//       key: "welcome".into(), project_path: entry.path.clone(),
//       saved_generation: entry.saved_gen, recovery_generation: entry.checkpoint_gen,
//       unsaved_secs: entry.unsaved(),
//       issues: entry.relink_rows().map(|r| RecoveryIssue {
//           row_id: r.stable_id(), kind: r.kind(),          // ChangedFile distinct
//           label: r.name(), path: r.path(), size_bytes: r.size(),
//           modified: r.timestamp(), source: r.observed_via(),
//           candidate: r.candidate().map(|c| (c.path, c.trust())),
//           available: r.actionable(), external: r.is_external(),
//       }).collect(),
//       busy: entry.scan_in_flight(), rescan_available: entry.can_rescan(),
//       clock_uncertain: entry.clock_uncertain(),
//       revision: entry.revision,
//   }, width)
//
// Hosts exposing Rescan/Cancel must validate the supplied key and revision
// just as they do for OpenCopy, Locate and KeepOriginal.
