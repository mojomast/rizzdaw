//! Explicit audio preflight of one Welcome offer. No controller, audio device
//! or plug-in is opened by inspection. Opening still uses the session guards.
use super::{Palette, RecentOffer, Studio, Transition, recovery_activation_key, request_open};
#[path = "review/guard.rs"]
pub(super) mod guard;
#[cfg(test)]
#[path = "review/tests.rs"]
mod tests;
use crate::workspace_ui::recovery_review::{self as ui, RecoveryReviewHost};
use anyhow::{Context, Result, ensure};
pub(super) use guard::Pin;
use rizz_core::ProjectId;
use rune::{Cx, El, ScrollSpec, Tx, col, el};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct State {
    ui: ui::RecoveryReviewUi,
    active: Option<Ticket>,
    worker: Option<JoinHandle<Result<Outcome>>>,
    lifetime: Option<Arc<()>>,
    outcome: Option<Outcome>,
    page: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct Ticket {
    session: ProjectId,
    revision: u64,
    token: ProjectId,
    offer: RecentOffer,
    pin: Option<Pin>,
    index: usize,
}

impl Ticket {
    fn current(&self, s: &Studio) -> bool {
        s.session_id == self.session
            && s.song.ctl.document_revision() == self.revision
            && s.prompt.is_none()
            && !s.project_path.active()
            && s.welcome.as_ref().is_some_and(|w| {
                w.review.active.as_ref() == Some(self)
                    && w.offers().get(self.index) == Some(&self.offer)
                    && w.pins.get(self.index) == Some(&self.pin)
            })
    }
}

struct Report {
    model: ui::RecoveryReviewModel<String>,
    source: String,
    comparison: String,
    links: String,
    times: String,
}

enum Outcome {
    Report(Box<Report>),
    Open { original: bool, checked_at: Instant },
    Failed(String),
}

pub(super) fn interrupt_stale(s: &mut Studio) -> bool {
    let Some(ticket) = s.welcome.as_ref().and_then(|w| w.review.active.as_ref()) else {
        return false;
    };
    if ticket.current(s) {
        return false;
    }
    let state = &mut s.welcome.as_mut().unwrap().review;
    state.clear();
    true
}

fn inspect(ticket: Ticket, alive: Weak<()>) -> Result<Outcome> {
    let offer = &ticket.offer;
    let pin = ticket
        .pin
        .context("Cannot review changed, linked or oversized projects (16 MiB limit).")?;
    let (id, _) =
        guard::generation(&offer.source, &offer.checkpoint).context("Invalid checkpoint owner")?;
    pin.checked(offer, &alive)?;
    let saved = pin.decode(&offer.source, 0)?;
    ensure!(saved.meta().id == id, "Original project identity changed");
    let (file, title) = super::labels::project(&offer.source, Some(&saved.meta().title));
    let source = match title {
        Some(title) => format!("{file}  ·  Title: {title}"),
        None => file,
    };
    let saved_summary = format!(
        "Saved: {:.1} BPM, {} tracks",
        saved.tempo().get(),
        saved.tracks().len()
    );
    drop(saved);
    ensure!(alive.strong_count() != 0, "Review closed");
    let doc = pin.decode(&offer.checkpoint, 1)?;
    ensure!(doc.meta().id == id, "Checkpoint project identity changed");
    ensure!(
        doc.media().len() <= 4096,
        "Too many audio references for preview"
    );
    let mut owners = BTreeMap::new();
    for track in doc.tracks() {
        for clip in track.clips() {
            if doc.media().contains_key(&clip.media()) {
                owners.entry(clip.media()).or_insert((track.name(), clip));
            }
        }
    }
    let mut issues = Vec::new();
    let mut unchecked = 0;
    let mut budget = 512 << 20;
    let mut missing = 0;
    let mut changed = 0;
    const LIMIT: usize = 128;
    for media in doc.media().values() {
        ensure!(alive.strong_count() != 0, "Review closed");
        let kind = match guard::audio(
            &pin.folder,
            media.path_relative(),
            media.content_hash().as_str(),
            &mut budget,
            &alive,
        ) {
            Ok(guard::Link::Verified) => continue,
            Ok(guard::Link::Missing) => {
                missing += 1;
                ui::IssueKind::MissingRecording
            }
            Ok(guard::Link::Changed) => {
                changed += 1;
                ui::IssueKind::ChangedFile
            }
            Ok(guard::Link::Unchecked) | Err(_) => {
                unchecked += 1;
                continue;
            }
        };
        if issues.len() == LIMIT {
            continue;
        }
        let owner = owners.get(&media.id());
        let generated = owner.is_some_and(|(_, clip)| rizz_engine::freeze::has_pattern(clip));
        let name = owner.map_or("Media pool", |(name, _)| *name);
        issues.push(ui::RecoveryIssue {
            row_id: media.id().to_string(),
            kind: if generated && kind == ui::IssueKind::MissingRecording {
                ui::IssueKind::GeneratedBacking
            } else {
                kind
            },
            label: format!(
                "{} · {}",
                match (kind, generated) {
                    (ui::IssueKind::ChangedFile, true) => "Generated backing in folder",
                    (ui::IssueKind::ChangedFile, false) => "Folder copy",
                    _ => "Missing in folder",
                },
                super::elide_middle(name, 30)
            ),
            // The guard only checks safe folder members. A skipped absolute
            // fallback is neither a verified external file nor a missing one.
            path: media.path_relative().map(str::to_owned),
            external: false,
            size_bytes: None,
            modified: None,
            source: if kind == ui::IssueKind::ChangedFile {
                "content hash"
            } else {
                "folder check"
            }
            .into(),
            candidate: None,
            // These are unavailable files. Repair operates on the entire
            // checkpoint through Media Recovery, never on a guessed row.
            available: false,
        });
    }
    let unavailable = missing + changed;
    let verified = doc.media().len() - unavailable - unchecked;
    let mut links = format!(
        "Folder audio: {verified} verified · {unavailable} unavailable ({missing} missing, {changed} changed) · {unchecked} unchecked · {} total",
        doc.media().len()
    );
    if unavailable > LIMIT {
        links.push_str(&format!(" · first {LIMIT} shown"));
    }
    let comparison = format!(
        "{saved_summary}   →   Checkpoint: {:.1} BPM, {} tracks",
        doc.tempo().get(),
        doc.tracks().len()
    );
    let times = format!(
        "File modified · Original: {} · Checkpoint: {}",
        super::labels::utc(pin.modified),
        super::labels::utc(offer.modified)
    );
    let model = ui::RecoveryReviewModel {
        key: ticket.token.to_string(),
        project_path: offer.source.display().to_string(),
        saved_generation: pin.hashes[0].to_hex()[..8].to_owned(),
        recovery_generation: pin.hashes[1].to_hex()[..8].to_owned(),
        unsaved_secs: None,
        clock_uncertain: pin.modified == offer.modified || offer.modified.elapsed().is_err(),
        // This report is published only after completion. Back cancels a
        // worker; a new Welcome scan is required to change the pinned inputs.
        busy: false,
        rescan_available: false,
        issues,
        revision: ticket.revision,
    };
    pin.checked(offer, &alive)?;
    Ok(Outcome::Report(Box::new(Report {
        model,
        source,
        comparison,
        links,
        times,
    })))
}

impl State {
    fn clear(&mut self) {
        // Retain the worker slot until the abandoned read has actually stopped.
        self.active = None;
        self.lifetime = None;
        self.outcome = None;
        self.page = 0;
        self.ui.cursor = None;
    }

    pub(super) fn active(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    fn run(&mut self, job: impl FnOnce() -> Result<Outcome> + Send + 'static) {
        self.outcome = None;
        match std::thread::Builder::new()
            .name("rune-review".into())
            .spawn(job)
        {
            Ok(worker) => self.worker = Some(worker),
            Err(_) => {
                self.outcome = Some(Outcome::Failed(
                    "Review could not start. Go back and retry.".into(),
                ))
            }
        }
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(worker) = self.worker.take_if(|w| w.is_finished()) else {
            return false;
        };
        let result = worker.join();
        if self.active.is_some() {
            self.outcome = Some(match result {
                Ok(Ok(result)) => result,
                Ok(Err(error)) => Outcome::Failed(error.to_string()),
                Err(_) => Outcome::Failed("Review interrupted. Go back and retry.".into()),
            });
        }
        true
    }
}

impl RecoveryReviewHost for Studio {
    fn recovery_review_ui(&self) -> &ui::RecoveryReviewUi {
        &self
            .welcome
            .as_ref()
            .expect("mounted Welcome review")
            .review
            .ui
    }

    fn recovery_review_ui_mut(&mut self) -> &mut ui::RecoveryReviewUi {
        &mut self
            .welcome
            .as_mut()
            .expect("mounted Welcome review")
            .review
            .ui
    }
}

pub(super) fn action(
    p: &Palette,
    key: &str,
    label: &str,
    width: f32,
    primary: bool,
    press: impl Fn(&mut Studio, &mut Tx) + Clone + 'static,
) -> El {
    p.control(key, label, width, primary, |_| {})
        .on_press(press.clone())
        .on_key(move |s: &mut Studio, event, tx| {
            if !recovery_activation_key(event, tx) {
                return false;
            }
            press(s, tx);
            true
        })
}

pub(super) fn button(s: &Studio, p: &Palette, index: usize) -> El {
    let welcome = s.welcome.as_ref().expect("mounted recovery offers");
    let offer = welcome.offers()[index].clone();
    let pin = welcome.pins.get(index).cloned().flatten();
    let session = s.session_id;
    let revision = s.song.ctl.document_revision();
    let label = format!("Review audio for {}", offer.source.display());
    action(
        p,
        &format!("welcome-review-{index}"),
        "Review audio",
        98.,
        false,
        move |s, tx| {
            let Some(w) = &mut s.welcome else { return };
            if s.session_id != session
                || s.song.ctl.document_revision() != revision
                || s.prompt.is_some()
                || s.project_path.active()
                || w.review.busy()
                || w.review.active.is_some()
                || w.offers().get(index) != Some(&offer)
                || w.pins.get(index) != Some(&pin)
            {
                return;
            }
            let ticket = Ticket {
                session,
                revision,
                token: ProjectId::new(),
                offer: offer.clone(),
                pin: pin.clone(),
                index,
            };
            w.review.active = Some(ticket.clone());
            let alive = Arc::downgrade(w.review.lifetime.insert(Arc::new(())));
            w.review.run(move || inspect(ticket, alive));
            tx.wake_after(std::time::Duration::from_millis(50));
            tx.instant();
        },
    )
    .label(label)
    .disabled(welcome.review.busy())
}

fn back(s: &mut Studio, tx: &mut Tx, token: ProjectId) {
    let Some(w) = &mut s.welcome else { return };
    let Some(ticket) = w.review.active.take_if(|ticket| ticket.token == token) else {
        return;
    };
    w.review.clear();
    if !w.review.busy() {
        tx.focus_when_shown(format!("welcome-review-{}", ticket.index), true);
    }
    tx.instant();
}

fn request(s: &mut Studio, tx: &mut Tx, ticket: &Ticket, original: bool) {
    if !ticket.current(s) {
        return;
    }
    let state = &mut s.welcome.as_mut().unwrap().review;
    let (Some(Outcome::Report(_)), Some(pin), Some(alive)) =
        (&state.outcome, ticket.pin.clone(), &state.lifetime)
    else {
        return;
    };
    let alive = Arc::downgrade(alive);
    let offer = ticket.offer.clone();
    state.run(move || {
        pin.checked(&offer, &alive)?;
        Ok(Outcome::Open {
            original,
            checked_at: Instant::now(),
        })
    });
    tx.wake_after(std::time::Duration::from_millis(50));
    tx.instant();
}

fn finish(s: &mut Studio, tx: &mut Tx, ticket: &Ticket) {
    if !ticket.current(s) {
        interrupt_stale(s);
        return;
    }
    let state = &mut s.welcome.as_mut().unwrap().review;
    let Some(Outcome::Open {
        original,
        checked_at,
    }) = state.outcome
    else {
        return;
    };
    // A suspended window can resume long after the worker checked the files.
    if checked_at.elapsed() > Duration::from_secs(2) {
        state.outcome = Some(Outcome::Failed(
            "Open timed out. Go back and review again.".into(),
        ));
        tx.instant();
        return;
    }
    let path = if original {
        &ticket.offer.source
    } else {
        &ticket.offer.checkpoint
    };
    let Some(pin) = &ticket.pin else { return };
    let generation = pin.hashes[usize::from(!original)];
    // Keep the reviewed generation across a dirty prompt. Cancel returns to
    // the offer list; accepting must not substitute a later save at this path.
    *state = State::default();
    request_open(s, tx, Transition::Reviewed(path.clone(), generation));
}

const PAGE: usize = 2;

pub(super) fn view(s: &Studio, p: &Palette, w: f32, h: f32, _cx: &mut Cx<Studio>) -> Option<El> {
    let state = &s.welcome.as_ref()?.review;
    let ticket = state.active.as_ref()?;
    let token = ticket.token;
    let u = p.scale;
    let width = (w - 28. * u).min(760. * u);
    let height = (h - 24. * u).min(428. * u);
    let pad = 16. * u;
    let inner = width - 2. * pad;
    let next_y = height - 44. * u;
    let stacked = inner < 396. * u
        && matches!(&state.outcome, Some(Outcome::Report(report)) if report.model.issues.len() > PAGE);
    let footer = if stacked { next_y - 34. * u } else { next_y };
    let mut panel = el()
        .key("welcome-audio-review")
        .role("dialog")
        .label("Review recovery audio")
        .modal_tx(false, move |s: &mut Studio, tx| back(s, tx, token))
        .size(width, height)
        .radius(8. * u)
        .fill(p.panel)
        .border(1., p.accent)
        .child(
            p.label("Recovery · audio check", 16., 680., p.ink)
                .absolute(pad, pad),
        )
        .child(
            action(p, "review-back", "Back", 76., false, move |s, tx| {
                back(s, tx, token)
            })
            .autofocus()
            .absolute(width - pad - 76. * u, 10. * u),
        );
    let mut body = col()
        .key("review-scroll")
        .gap(4. * u)
        .size(inner, (footer - 54. * u).max(1.))
        .scroll(ScrollSpec::default());
    let current = ticket.current(s);
    let outcome = current.then_some(state.outcome.as_ref()).flatten();
    match outcome {
        Some(Outcome::Report(report)) => {
            let total = report.model.issues.len();
            let start = state.page * PAGE;
            body = body
                .child(
                    p.label(&report.source, 14., 650., p.ink)
                        .key("review-source")
                        .help(report.model.project_path.clone())
                        .truncate_middle()
                        .w(inner),
                )
                .child(
                    p.label(&report.comparison, 13., 600., p.ink)
                        .key("review-comparison")
                        .wrap()
                        .w(inner),
                )
                .child(
                    p.label(&report.links, 12., 600., p.accent)
                        .key("review-links")
                        .wrap()
                        .w(inner),
                )
                .child(p.label(&report.times, 11., 500., p.dim).key("review-times")
                    .help(format!("File hash prefixes · original {} · checkpoint {}", report.model.saved_generation, report.model.recovery_generation))
                    .w(inner).wrap())
                .child(
                    p.label(
                        "External audio not checked. Open may access it. Repairs save a separate copy.",
                        12., 550., p.ink,
                    )
                    .key("review-guidance")
                    .wrap()
                    .w(inner),
                )
                .child(ui::checkpoint_page(
                    s,
                    s.direction().tokens(),
                    &report.model,
                    inner,
                    start..(start + PAGE).min(total),
                ));
            let chosen = ticket.clone();
            panel = panel.child(
                action(
                    p,
                    "review-checkpoint",
                    "Open checkpoint",
                    144.,
                    true,
                    move |s, tx| request(s, tx, &chosen, false),
                )
                .absolute(pad, footer),
            );
            let chosen = ticket.clone();
            panel = panel.child(
                action(
                    p,
                    "review-original",
                    "Open original",
                    124.,
                    false,
                    move |s, tx| request(s, tx, &chosen, true),
                )
                .absolute(pad + 152. * u, footer),
            );
            if total > PAGE {
                let pages = total.div_ceil(PAGE);
                let page = state.page;
                let chosen = ticket.clone();
                panel = panel.child(
                    action(
                        p,
                        "review-next",
                        &format!("Next · {}/{}", page + 1, pages),
                        112.,
                        false,
                        move |s, tx| {
                            if !chosen.current(s) {
                                return;
                            }
                            let review = &mut s.welcome.as_mut().unwrap().review;
                            if review.page == page
                                && matches!(review.outcome, Some(Outcome::Report(_)))
                            {
                                review.page = (page + 1) % pages;
                                review.ui.cursor = None;
                                tx.instant();
                            }
                        },
                    )
                    .absolute(width - pad - 112. * u, next_y),
                );
            }
        }
        Some(Outcome::Open { .. }) => {
            // Poll never owns a Tx. Dispatch the validated transition once,
            // from a mounted callback, never while building the view.
            let chosen = ticket.clone();
            body = body.child(
                el().key("review-open-ready")
                    .size(1., 1.)
                    .on_mount(move |s: &mut Studio, tx| finish(s, tx, &chosen)),
            );
        }
        _ => {
            let message = match outcome {
                Some(Outcome::Failed(reason)) => reason.as_str(),
                _ if !current => "Selection changed. Go back and review the project again.",
                _ => "Checking the saved project, checkpoint and audio links…",
            };
            body = body.child(
                p.label(message, 13., 550., p.ink)
                    .key("review-status")
                    .label(message.to_owned())
                    .wrap_anywhere()
                    .w(inner),
            );
        }
    }
    Some(
        el().key("welcome-screen").size(w, h).fill(p.bg).child(
            panel
                .child(body.absolute(pad, 48. * u))
                .absolute((w - width) / 2., (h - height) / 2.),
        ),
    )
}
