use super::Studio;
use rune::{FileDialogOptions, Tx};
use std::path::Path;

#[cfg(feature = "workspace-experimental")]
use crate::workspace_ui::portability_collect::{
    self, CollectState, ItemOwnership, MediaItem, MediaState, PortabilityAction, PortabilityModel,
};
#[cfg(feature = "workspace-experimental")]
use rizzdaw_rune::controller::{CollectionReview, ReviewMediaState};

#[cfg(test)]
#[path = "collect/tests.rs"]
mod tests;

#[derive(Default)]
pub struct State {
    #[cfg(feature = "workspace-experimental")]
    review: Option<Review>,
}

impl State {
    pub(crate) fn reviewing(&self) -> bool {
        #[cfg(feature = "workspace-experimental")]
        {
            self.review.is_some()
        }
        #[cfg(not(feature = "workspace-experimental"))]
        {
            false
        }
    }
}

#[cfg(feature = "workspace-experimental")]
const REVIEW_KEY: &str = "collect";

#[cfg(feature = "workspace-experimental")]
struct Review {
    manual: bool,
    session: rizz_core::ProjectId,
    revision: u64,
    source: std::path::PathBuf,
    data: Option<CollectionReview>,
    blocked: Option<String>,
    error: Option<String>,
}

fn folder_options(s: &Studio) -> FileDialogOptions {
    FileDialogOptions {
        title: "Choose a parent folder for a copy · Active project stays open".into(),
        directory: s.song.ctl.source().parent().map(Into::into),
        ..Default::default()
    }
}

fn begin_choose(s: &mut Studio, manual: bool, tx: &mut Tx) {
    if manual {
        s.choose_collect_folder(tx, None);
    } else {
        let options = folder_options(s);
        s.choose_collect_folder(tx, Some(options));
    }
}

pub fn start(s: &mut Studio, tx: &mut Tx) {
    #[cfg(feature = "workspace-experimental")]
    {
        open_review(s, false, tx);
    }
    #[cfg(not(feature = "workspace-experimental"))]
    {
        begin_choose(s, false, tx);
    }
}

/// Available even when the native picker never replies or reports Cancel.
pub fn start_path(s: &mut Studio, tx: &mut Tx) {
    #[cfg(feature = "workspace-experimental")]
    {
        open_review(s, true, tx);
    }
    #[cfg(not(feature = "workspace-experimental"))]
    {
        begin_choose(s, true, tx);
    }
}

/// Both routes copy the live snapshot without saving or switching projects.
pub(crate) fn collect_into(s: &mut Studio, parent: &Path) -> bool {
    match s.song.ctl.collect_copy(parent) {
        Ok(path) => {
            // The controller can skip incomplete folders. Show its actual
            // destination before the footer truncates the absolute path.
            let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
            let status = if s.song.ctl.undo_stack().is_dirty() {
                " · Active edits still unsaved"
            } else {
                ""
            };
            s.notice = format!(
                "Collected copy · {}{status} · Move the whole folder with {} · Current session stays open: {}",
                folder.to_string_lossy(),
                path.display(),
                s.song.ctl.source().display()
            );
            #[cfg(feature = "workspace-experimental")]
            {
                s.collect.review = None;
            }
            true
        }
        Err(e) => {
            let detail = format!("{e:#}");
            s.notice = format!("Collect failed: {detail}");
            #[cfg(feature = "workspace-experimental")]
            if s.collect.review.is_some() {
                // A failed attempt may have exposed changed, missing or
                // unreadable media (and may even have published a pending
                // print). Re-read the verified snapshot instead of showing
                // the pre-attempt state as if it were still true.
                refresh_review_state(s);
                if let Some(review) = s.collect.review.as_mut() {
                    review.error = Some(detail);
                }
            }
            false
        }
    }
}

#[cfg(feature = "workspace-experimental")]
fn refresh_review_state(s: &mut Studio) {
    if s.collect.review.is_none() {
        return;
    }
    let session = s.session_id;
    let revision = s.song.ctl.document_revision();
    let source = s.song.ctl.source().to_owned();
    let (data, blocked) = match s.song.ctl.collection_review() {
        Ok(review) => (Some(review), None),
        Err(error) => (None, Some(format!("{error:#}"))),
    };
    if let Some(review) = s.collect.review.as_mut() {
        review.session = session;
        review.revision = revision;
        review.source = source;
        review.data = data;
        review.blocked = blocked;
    }
}

#[cfg(feature = "workspace-experimental")]
fn open_review(s: &mut Studio, manual: bool, tx: &mut Tx) {
    if s.saving.is_some() {
        s.notice = "Save in progress · retry your request after saving finishes".into();
        return;
    }
    if s.prompt.is_some() || s.project_path.active() {
        return;
    }
    let session = s.session_id;
    let revision = s.song.ctl.document_revision();
    let source = s.song.ctl.source().to_owned();
    let (data, blocked) = match s.song.ctl.collection_review() {
        Ok(review) => (Some(review), None),
        Err(error) => (None, Some(format!("{error:#}"))),
    };
    let ready = blocked.is_none()
        && data.as_ref().is_some_and(|review| {
            media_blocker(review).is_none() && review.admission_error.is_none()
        });
    s.collect.review = Some(Review {
        manual,
        session,
        revision,
        source,
        data,
        blocked,
        error: None,
    });
    tx.cancel_pointer();
    tx.instant();
    tx.focus_when_shown(
        if ready {
            "wui-collect-choosedest"
        } else {
            "collect-review-cancel"
        },
        true,
    );
}

#[cfg(feature = "workspace-experimental")]
fn cancel_review(s: &mut Studio, tx: &mut Tx) {
    if s.collect.review.take().is_some() {
        tx.cancel_pointer();
        tx.instant();
    }
}

#[cfg(feature = "workspace-experimental")]
fn refresh_review(s: &mut Studio, tx: &mut Tx) {
    if !s.collect.reviewing() || s.project_path.active() || s.prompt.is_some() {
        return;
    }
    let manual = s
        .collect
        .review
        .as_ref()
        .is_some_and(|review| review.manual);
    open_review(s, manual, tx);
}

#[cfg(feature = "workspace-experimental")]
fn media_blocker(review: &CollectionReview) -> Option<String> {
    let mut missing = 0usize;
    let mut changed = 0usize;
    let mut unreadable = 0usize;
    for item in &review.items {
        match item.state {
            ReviewMediaState::Missing => missing += 1,
            ReviewMediaState::Changed { .. } => changed += 1,
            ReviewMediaState::Unreadable { .. } => unreadable += 1,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if missing > 0 {
        parts.push(format!("{missing} missing"));
    }
    if changed > 0 {
        parts.push(format!("{changed} changed"));
    }
    if unreadable > 0 {
        parts.push(format!("{unreadable} unreadable"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!(
            "unresolved source media ({}) — restore or relink, then refresh",
            parts.join(", ")
        ))
    }
}

#[cfg(feature = "workspace-experimental")]
fn review_blocker(s: &Studio, review: &Review) -> Option<String> {
    if s.session_id != review.session
        || s.song.ctl.document_revision() != review.revision
        || s.song.ctl.source() != review.source
    {
        return Some("project changed since this review — refresh to verify media again".into());
    }
    if let Some(reason) = &review.blocked {
        return Some(reason.clone());
    }
    let Some(data) = &review.data else {
        return Some("media verification did not complete — refresh to retry".into());
    };
    if let Some(reason) = media_blocker(data) {
        return Some(reason);
    }
    data.admission_error
        .as_ref()
        .map(|error| format!("collection preflight refused: {error}"))
}

#[cfg(feature = "workspace-experimental")]
fn review_model(s: &Studio, review: &Review) -> PortabilityModel {
    let mut items = Vec::new();
    if let Some(data) = &review.data {
        for media in &data.items {
            let state = match &media.state {
                ReviewMediaState::Present { .. } => MediaState::Present,
                ReviewMediaState::External { volume, .. } => MediaState::External {
                    volume: volume.clone(),
                },
                ReviewMediaState::PendingPrint { .. } => MediaState::PendingPrint {
                    detail: "in memory; written when collecting, not yet on disk".into(),
                },
                ReviewMediaState::Missing => MediaState::Missing {
                    reason: "not found at the recorded relative or absolute path".into(),
                },
                ReviewMediaState::Changed { detail } => MediaState::Changed {
                    detail: detail.clone(),
                },
                ReviewMediaState::Unreadable { detail } => MediaState::Unreadable {
                    reason: detail.clone(),
                },
            };
            let ownership = match media.generated {
                Some(generator) => ItemOwnership::Generated {
                    generator: generator.to_owned(),
                },
                None => ItemOwnership::Original,
            };
            let mut source_path = media.source_path.clone();
            if data
                .items
                .iter()
                .filter(|other| other.basename == media.basename)
                .count()
                > 1
            {
                let fingerprint: String = media.content_hash.chars().take(8).collect();
                source_path = format!("{source_path} · BLAKE3 {fingerprint}");
            }
            items.push(MediaItem {
                key: media.id.to_string(),
                basename: media.basename.clone(),
                state,
                ownership,
                source_path,
                verified_copy: false,
                adopted: false,
                // The controller has no candidate-search facility; never guess
                // replacements. Duplicate display names are surfaced separately.
                candidates: Vec::new(),
            });
        }
    }
    let blocked = review_blocker(s, review);
    PortabilityModel {
        key: REVIEW_KEY.into(),
        items,
        collect: match blocked {
            Some(reason) => CollectState::Blocked { reason },
            None => CollectState::Idle,
        },
        dest_path: None,
        existing_target: false,
        dirty_after_publish: false,
        copy_only_confirmed: false,
        dirty_confirm_given: false,
        supports_publication: false,
        supports_reveal: false,
        session: review.session.as_uuid().as_u64_pair().0,
        revision: review.revision,
    }
}

#[cfg(feature = "workspace-experimental")]
fn handle_portability_action(s: &mut Studio, action: PortabilityAction, tx: Option<&mut Tx>) {
    let PortabilityAction::ChooseDestination {
        key,
        session,
        revision,
    } = action
    else {
        return;
    };
    if key != REVIEW_KEY {
        return;
    }
    let info = s.collect.review.as_ref().map(|review| {
        let current = review.session == s.session_id
            && review.revision == s.song.ctl.document_revision()
            && review.source == s.song.ctl.source()
            && session == review.session.as_uuid().as_u64_pair().0
            && revision == review.revision;
        let blocked = review_blocker(s, review).is_some();
        (current, blocked, review.manual)
    });
    let Some((current, blocked, manual)) = info else {
        return;
    };
    if !current {
        s.notice = "Project changed while reviewing media · retry Collect".into();
        return;
    }
    if blocked {
        return;
    }
    let Some(tx) = tx else {
        return;
    };
    begin_choose(s, manual, tx);
}

#[cfg(feature = "workspace-experimental")]
impl crate::workspace_ui::portability_collect::PortabilityHost for Studio {
    fn portability_intent(&mut self, action: PortabilityAction) {
        handle_portability_action(self, action, None);
    }

    fn portability_intent_tx(&mut self, action: PortabilityAction, tx: &mut Tx) {
        handle_portability_action(self, action, Some(tx));
    }
}

#[cfg(feature = "workspace-experimental")]
pub(crate) fn overlay(
    s: &Studio,
    cx: &mut rune::Cx<Studio>,
    p: &super::Palette,
    w: f32,
    h: f32,
) -> Option<rune::El> {
    if s.welcome.is_some() {
        return None;
    }
    let review = s.collect.review.as_ref()?;
    let u = p.scale;
    let width = (w - 24. * u).clamp(300. * u, 660. * u);
    let height = (h - 24. * u).clamp(220. * u, 560. * u);
    let pad = 16. * u;
    let inner = (width - 2. * pad).max(120.);
    let body_top = 104. * u;
    let body_height = (height - body_top - 48. * u).max(60. * u);
    let model = review_model(s, review);
    let t = s.direction().tokens();
    let mut body = rune::col()
        .key("collect-review-scroll")
        .gap(4. * u)
        .size(inner, body_height)
        .scroll(rune::ScrollSpec::default());
    if let Some(error) = &review.error {
        body = body.child(
            p.label(
                format!("Last collect attempt failed: {error}"),
                12.,
                600.,
                t.danger,
            )
            .key("collect-review-error")
            .w(inner)
            .wrap(),
        );
    }
    body = body.child(portability_collect::view::<Studio>(s, cx, t, &model, inner));
    let panel = rune::el()
        .key("collect-review")
        .role("dialog")
        .label("Collect a copy")
        .modal_tx(false, move |s: &mut Studio, tx: &mut Tx| {
            cancel_review(s, tx);
        })
        .on_escape(move |s: &mut Studio, tx: &mut Tx| cancel_review(s, tx))
        .size(width, height)
        .radius(8. * u)
        .fill(p.panel)
        .border(1., p.accent)
        .child(
            p.label("Collect a copy", 16., 700., p.accent)
                .absolute(pad, 14. * u),
        )
        .child(
            p.control(
                "collect-review-cancel",
                "Cancel · Esc",
                108.,
                false,
                |_| {},
            )
            .on_press(|s: &mut Studio, tx: &mut Tx| cancel_review(s, tx))
            .absolute(width - pad - 108. * u, 10. * u),
        )
        .child(
            p.label(
                "Verified media review by recorded path and BLAKE3 hash; nothing is guessed or substituted. Collect creates a separate copy; the active project and its media stay open and unchanged. Opening the copy is a separate step.",
                12.,
                500.,
                p.ink,
            )
            .key("collect-review-guidance")
            .w(inner)
            .wrap()
            .absolute(pad, 44. * u),
        )
        .child(body.absolute(pad, body_top))
        .child(
            p.control(
                "collect-review-refresh",
                "Refresh review",
                124.,
                false,
                |_| {},
            )
            .on_press(|s: &mut Studio, tx: &mut Tx| refresh_review(s, tx))
            .absolute(pad, height - 38. * u),
        );
    Some(
        rune::el()
            .absolute(0., 0.)
            .size(w, h)
            .center()
            .fill(p.bg.alpha(0.72))
            .child(panel),
    )
}
