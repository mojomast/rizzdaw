//! UIW325–336: Studio Output / Relink portability — collect-and-verify flow.
//! Passive per refresh — the host owns every truth: media states, copy
//! progress, verification, publication. No real device or filesystem
//! actions — every action is a typed intent carrying session + revision so
//! stale interactions are refused host-side, never applied.
//!
//! Contract notes:
//! - A verified copy is strictly separate from adoption: `verified_copy`
//!   never implies `adopted`; publication is a distinct explicit step.
//! - After publication, a dirty session requires a SECOND dirty-session
//!   confirmation before the flow completes (per coordinator).
//! - An existing target is REFUSED — never silently overwritten.
//! - Fallbacks: long paths ellipsize preserving volume front + basename;
//!   ambiguous matches render every candidate distinctly, never an
//!   arbitrary pick.
//!
//! 336 small adapter example — suppressing unsupported operations:
//!
//!   portability_collect::view(s, cx, t, &PortabilityModel {
//!       items: host.media_items(),
//!       collect: host.collect_state(),
//!       dest_path: host.destination(),
//!       existing_target: host.existing_target(),
//!       supports_publication: caps.can_publish,
//!       supports_reveal: caps.can_reveal,
//!       session: host.session_id(), revision: host.revision(), ..
//!   }, width)
//! Unsupported operations never mount controls — and a caption explains
//! honestly what the adapter cannot do instead of rendering empty rows.

use crate::design::{Tokens, CAPTION};
use rune::{col, row, text, Cx, El, Key};

/// 325: missing vs external vs changed vs present — never conflated.
#[derive(Clone, Debug, PartialEq)]
pub enum MediaState {
    Present,
    Missing { reason: String },
    External { volume: String },
    Changed { detail: String },
    /// 337: generated print held in memory; collection writes it, not on disk yet.
    PendingPrint { detail: String },
    /// 338: file exists but verification could not read it.
    Unreadable { reason: String },
}

/// 326: generated ownership — a generated file is not an original capture.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemOwnership {
    Original,
    Generated { generator: String },
}

#[derive(Clone, Debug)]
pub struct MediaItem {
    pub key: String,
    pub basename: String,
    pub state: MediaState,
    pub ownership: ItemOwnership,
    /// Display-form source path (host may pre-ellipsize; `ellipsize_path`
    /// is the shared helper).
    pub source_path: String,
    /// Copy verified byte-exact — kept separate from adoption.
    pub verified_copy: bool,
    /// Project references the verified copy (only after publication).
    pub adopted: bool,
    /// Ambiguous relink candidates (fallback) — more than one means no
    /// arbitrary pick.
    pub candidates: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CollectState {
    Idle,
    DestinationChosen,
    Copying { done: u32, total: u32 },
    /// 330: verified copies complete; publication pending — the project is
    /// unchanged.
    PendingPublication,
    Published,
    /// 331: disk error distinct, actionable; copies so far are kept.
    DiskError { reason: String },
    Cancelled,
    /// 337: source preflight blocked before any copy; project unchanged.
    Blocked { reason: String },
}

#[derive(Clone, Debug)]
pub struct PortabilityModel {
    pub key: String,
    pub items: Vec<MediaItem>,
    pub collect: CollectState,
    /// 328: collect destination exact.
    pub dest_path: Option<String>,
    /// 329: the destination already contains target files.
    pub existing_target: bool,
    /// 330: unsaved changes exist after publication — second confirmation.
    pub dirty_after_publish: bool,
    /// 334: copy-only confirmation explicitly given.
    pub copy_only_confirmed: bool,
    /// 330: dirty-session confirmation after publication.
    pub dirty_confirm_given: bool,
    /// 336: capability suppression — unsupported never rendered empty.
    pub supports_publication: bool,
    pub supports_reveal: bool,
    pub session: u64,
    pub revision: u64,
}

#[derive(Clone, Debug)]
pub enum PortabilityAction {
    ChooseDestination { key: String, session: u64, revision: u64 },
    /// 332: retry and cancel are distinct intents.
    Retry { key: String, session: u64, revision: u64 },
    Cancel { key: String, session: u64, revision: u64 },
    /// 333: reveal original — typed intent only, never a filesystem action.
    RevealOriginal { key: String, item: String, session: u64, revision: u64 },
    /// 334: copy-only confirmation.
    ConfirmCopyOnly { key: String, session: u64, revision: u64 },
    PublishAdopt { key: String, session: u64, revision: u64 },
    /// 330: second dirty-session confirmation after publication.
    ConfirmDirtyPublish { key: String, session: u64, revision: u64 },
}

pub trait PortabilityHost {
    fn portability_intent(&mut self, _action: PortabilityAction) {}
    /// Optional hook that receives the frame transaction, for hosts that must
    /// open a chooser or move focus immediately. Defaults to the
    /// transaction-free hook so passive hosts keep working unchanged.
    fn portability_intent_tx(&mut self, action: PortabilityAction, _tx: &mut rune::Tx) {
        self.portability_intent(action);
    }
}

fn state_text(state: &MediaState) -> String {
    match state {
        MediaState::Present => "present".into(),
        MediaState::Missing { reason } => format!("missing — {reason}"),
        MediaState::External { volume } => format!("external on {volume} — copy required for portability"),
        MediaState::Changed { detail } => format!("changed since reference — {detail}"),
        MediaState::PendingPrint { detail } => format!("pending print — {detail}"),
        MediaState::Unreadable { reason } => format!("unreadable — {reason}"),
    }
}

/// Long-path ellipsis fallback: preserve the volume-distinguishing front and
/// the basename, ellipsize the middle.
pub fn ellipsize_path(path: &str, max_chars: usize) -> String {
    let len = path.chars().count();
    if len <= max_chars {
        return path.into();
    }
    let tail = path.rsplit('/').next().unwrap_or(path);
    let tail_len = tail.chars().count();
    let front_len = max_chars.saturating_sub(tail_len + 2);
    let front: String = path.chars().take(front_len).collect();
    format!("{front}…/{tail}")
}

#[allow(clippy::too_many_arguments)]
fn action_button<S: PortabilityHost + 'static>(
    key: String,
    label: &str,
    color: rune::Color,
    mkey: String,
    session: u64,
    revision: u64,
    act: impl Fn(String, u64, u64) -> PortabilityAction + Clone + Send + Sync + 'static,
) -> El {
    let mkey2 = mkey.clone();
    let act2 = act.clone();
    row()
        .key(key)
        .role("button")
        .focusable(true)
        .label(label.to_owned())
        .child(text(label.to_owned()).font(CAPTION).color(color))
        .on_press(move |s: &mut S, tx: &mut rune::Tx| {
            s.portability_intent_tx(act(mkey.clone(), session, revision), tx);
        })
        .on_key(move |s: &mut S, ev, tx| {
            if ev.key == Key::Enter {
                s.portability_intent_tx(act2(mkey2.clone(), session, revision), tx);
                true
            } else {
                false
            }
        })
}

pub fn view<S: PortabilityHost + 'static>(
    s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &PortabilityModel,
    width: f32,
) -> El {
    let _ = s;
    let key = format!("wui-{}", model.key);
    let (session, revision) = (model.session, model.revision);
    let mkey = model.key.clone();

    let missing = model.items.iter().filter(|i| matches!(i.state, MediaState::Missing { .. })).count();
    let external = model.items.iter().filter(|i| matches!(i.state, MediaState::External { .. })).count();
    let changed = model.items.iter().filter(|i| matches!(i.state, MediaState::Changed { .. })).count();
    let unreadable = model.items.iter().filter(|i| matches!(i.state, MediaState::Unreadable { .. })).count();
    let pending = model.items.iter().filter(|i| matches!(i.state, MediaState::PendingPrint { .. })).count();
    let inner = (width - 12.0).max(80.0);

    let mut root = col()
        .key(key.clone())
        .w(width)
        .role("group")
        .focusable(true)
        .label(format!(
            "collect for portability: {} items, {} missing, {} external, {} changed, {} unreadable, {} pending",
            model.items.len(), missing, external, changed, unreadable, pending
        ))
        .gap(2.0);

    // 325/326/333: per-item truths.
    for item in &model.items {
        let ik = format!("{key}-item-{}", item.key);
        let ownership = match &item.ownership {
            ItemOwnership::Original => "original or imported source".to_string(),
            ItemOwnership::Generated { generator } => format!("generated by {generator}"),
        };
        let mut lines = col().key(ik.clone()).w(inner).gap(1.0);
        lines = lines.child(
            text(format!("{} — {}", item.basename, state_text(&item.state)))
                .font(CAPTION)
                .w(inner)
                .wrap()
                .color(t.text)
                .key(format!("{ik}-state")),
        );
        lines = lines.child(
            text(format!("{ownership} · {}", item.source_path))
                .font(CAPTION)
                .w(inner)
                .wrap_anywhere()
                .help(item.source_path.clone())
                .color(t.secondary)
                .key(format!("{ik}-path")),
        );
        // verified copy separate from adoption — three independent truths.
        let copy_truth = if item.adopted {
            "adopted — project references the verified copy"
        } else if item.verified_copy {
            "verified copy exists — not yet adopted"
        } else {
            "no verified copy"
        };
        lines = lines.child(
            text(copy_truth)
                .font(CAPTION)
                .w(inner)
                .wrap()
                .color(if item.verified_copy { t.ok } else { t.secondary })
                .key(format!("{ik}-copytruth")),
        );
        // ambiguous-match fallback: every candidate distinct, no arbitrary pick.
        if item.candidates.len() > 1 {
            lines = lines.child(
                text(format!(
                    "ambiguous match — {} candidates, choose explicitly:",
                    item.candidates.len()
                ))
                .font(CAPTION)
                .w(inner)
                .wrap()
                .color(t.warning)
                .key(format!("{ik}-ambig")),
            );
            for (i, cand) in item.candidates.iter().enumerate() {
                lines = lines.child(
                    text(format!("candidate {}: {cand}", i + 1))
                        .font(CAPTION)
                        .w(inner)
                        .wrap_anywhere()
                        .color(t.secondary)
                        .key(format!("{ik}-cand-{i}")),
                );
            }
        }
        root = root.child(lines);
        // 333: reveal original — suppressed when unsupported (336).
        if model.supports_reveal && item.verified_copy {
            let item_key = item.key.clone();
            root = root.child(action_button::<S>(
                format!("{ik}-reveal"),
                &format!("reveal original of {}", item.basename),
                t.accent,
                mkey.clone(),
                session,
                revision,
                move |k, se, rv| PortabilityAction::RevealOriginal {
                    key: k,
                    item: item_key.clone(),
                    session: se,
                    revision: rv,
                },
            ));
        }
    }

    // 327: duplicate basenames surfaced — never silently merged.
    let mut dupes: Vec<String> = Vec::new();
    for (i, a) in model.items.iter().enumerate() {
        if model.items[i + 1..].iter().any(|b| b.basename == a.basename) && !dupes.contains(&a.basename) {
            dupes.push(a.basename.clone());
        }
    }
    if !dupes.is_empty() {
        root = root.child(
            text(format!(
                "duplicate basenames: {} — each keeps its own verified copy, never merged",
                dupes.join(", ")
            ))
            .font(CAPTION)
            .w(inner)
            .wrap()
            .color(t.warning)
            .key(format!("{key}-dupes")),
        );
    }

    // 328/329: destination exact + existing-target refusal.
    match &model.dest_path {
        None => {
            root = root.child(
                text("no collect destination chosen")
                    .font(CAPTION)
                    .w(inner)
                    .wrap()
                    .color(t.secondary)
                    .key(format!("{key}-dest")),
            );
        }
        Some(p) => {
            root = root.child(
                text(format!("collect destination: {p}"))
                    .font(CAPTION)
                    .w(inner)
                    .wrap_anywhere()
                    .color(t.text)
                    .key(format!("{key}-dest")),
            );
            if model.existing_target {
                root = root.child(
                    text("existing target files at destination — copy REFUSED, nothing overwritten; choose another destination or clear it yourself")
                        .font(CAPTION)
                        .w(inner)
                        .wrap()
                        .color(t.warning)
                        .key(format!("{key}-refusal")),
                );
            }
        }
    }

    // 330/331: flow state exact.
    let flow = match &model.collect {
        CollectState::Idle => {
            "ready — choosing a destination creates a separate copy; this session stays open"
                .to_string()
        }
        CollectState::DestinationChosen => "destination chosen — ready to copy".into(),
        CollectState::Copying { done, total } => format!("copying {done} of {total}"),
        CollectState::PendingPublication => {
            "verified copies complete — publication pending; project unchanged".into()
        }
        CollectState::Published => "published — project references verified copies".into(),
        CollectState::DiskError { reason } => {
            format!("disk error — {reason}; copies so far are kept, nothing deleted")
        }
        CollectState::Cancelled => "cancelled — verified copies kept, project unchanged".into(),
        CollectState::Blocked { reason } => {
            format!("cannot collect — {reason}; nothing copied and the project is unchanged")
        }
    };
    let flow_is_error = matches!(
        model.collect,
        CollectState::DiskError { .. } | CollectState::Blocked { .. }
    );
    root = root.child(
        text(flow)
            .font(CAPTION)
            .w(inner)
            .wrap()
            .color(if flow_is_error { t.danger } else { t.text })
            .key(format!("{key}-flow")),
    );

    // 332: retry and cancel distinct.
    if matches!(model.collect, CollectState::DiskError { .. } | CollectState::Cancelled) {
        root = root.child(action_button::<S>(
            format!("{key}-retry"),
            "retry copy — resumes remaining items only",
            t.accent,
            mkey.clone(),
            session,
            revision,
            |k, se, rv| PortabilityAction::Retry { key: k, session: se, revision: rv },
        ));
    }
    if matches!(model.collect, CollectState::Copying { .. }) {
        root = root.child(action_button::<S>(
            format!("{key}-cancel"),
            "cancel copy — verified copies so far are kept",
            t.accent,
            mkey.clone(),
            session,
            revision,
            |k, se, rv| PortabilityAction::Cancel { key: k, session: se, revision: rv },
        ));
    }

    // 334: copy-only confirmation — copies verified, project stays unchanged.
    if matches!(model.collect, CollectState::PendingPublication) && !model.copy_only_confirmed {
        root = root.child(action_button::<S>(
            format!("{key}-copyonly"),
            "confirm copy-only — verified copies kept; the project is NOT changed",
            t.accent,
            mkey.clone(),
            session,
            revision,
            |k, se, rv| PortabilityAction::ConfirmCopyOnly { key: k, session: se, revision: rv },
        ));
    }

    // 330: publication distinct and explicit, suppressible by adapter (336).
    if model.supports_publication
        && matches!(model.collect, CollectState::PendingPublication)
        && model.copy_only_confirmed
    {
        root = root.child(action_button::<S>(
            format!("{key}-publish"),
            "publish — adopt verified copies into the project",
            t.accent,
            mkey.clone(),
            session,
            revision,
            |k, se, rv| PortabilityAction::PublishAdopt { key: k, session: se, revision: rv },
        ));
    }
    if !model.supports_publication && matches!(model.collect, CollectState::PendingPublication) {
        root = root.child(
            text("this host cannot publish — verified copies only")
                .font(CAPTION)
                .w(inner)
                .wrap()
                .color(t.secondary)
                .key(format!("{key}-nopub")),
        );
    }

    // 330 note: second dirty-session confirmation after publication.
    if matches!(model.collect, CollectState::Published)
        && model.dirty_after_publish
        && !model.dirty_confirm_given
    {
        root = root.child(action_button::<S>(
            format!("{key}-dirtyconfirm"),
            "session has unsaved changes after publication — confirm to finish",
            t.warning,
            mkey.clone(),
            session,
            revision,
            |k, se, rv| PortabilityAction::ConfirmDirtyPublish { key: k, session: se, revision: rv },
        ));
    }

    // 328/335: choose destination — compact keyboard target always in idle.
    if matches!(model.collect, CollectState::Idle) {
        root = root.child(action_button::<S>(
            format!("{key}-choosedest"),
            "choose destination…",
            t.accent,
            mkey.clone(),
            session,
            revision,
            |k, se, rv| PortabilityAction::ChooseDestination { key: k, session: se, revision: rv },
        ));
    }

    root
}
