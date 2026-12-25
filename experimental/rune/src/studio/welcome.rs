//! Startup welcome screen: a full-window hub in the Studio One Start Page /
//! Bitwig Dashboard tradition — recents beside creation, demos, learning and
//! setup — rendered instead of the studio chrome until the musician enters.
//!
//! The demonstration project loads underneath, so "explore the demo" is just
//! a dismissal, and every other action goes through the ordinary session
//! transition machinery with its dirty-guards and integrity checks intact.
//!
//! Metadata is genuine: document title, tempo, track count and arrangement
//! length are peeked from the project file itself, a few per poll tick so a
//! long recent list never blocks the first frame. Nothing is fabricated —
//! rows without a finished peek show the path alone.

use super::projmeta::{Peek, peek};
use super::templates::{self, TemplateSpec};
use super::{Palette, Studio};
use crate::session::Transition;
use rizzdaw_rune::controller::recovery::{RecentOffer, recent_offers};
use rizzdaw_rune::design::tooltip_keys;
use rune::{Cx, El, ScrollSpec, Tx, el};
use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

#[cfg(feature = "workspace-experimental")]
#[path = "welcome/examples.rs"]
mod examples;
#[path = "welcome/labels.rs"]
mod labels;
#[cfg(feature = "workspace-experimental")]
#[path = "welcome/review.rs"]
mod review;

struct Scan {
    offers: Vec<RecentOffer>,
    #[cfg(feature = "workspace-experimental")]
    pins: Vec<Option<review::Pin>>,
}
type ScanWorker = JoinHandle<Scan>;
#[cfg(test)]
type ScanSpawn = fn(Vec<PathBuf>) -> std::io::Result<ScanWorker>;

fn spawn_scan(paths: Vec<PathBuf>) -> std::io::Result<ScanWorker> {
    std::thread::Builder::new()
        .name("welcome-recovery-scan".into())
        .spawn(move || {
            let offers = recent_offers(&paths);
            Scan {
                #[cfg(feature = "workspace-experimental")]
                pins: offers
                    .iter()
                    .map(|offer| review::Pin::capture(offer).ok())
                    .collect(),
                offers,
            }
        })
}

enum ScanFailure {
    Start(std::io::Error),
    Interrupted,
}

enum Lookup {
    Checking,
    Empty,
    Offered,
    Interrupted,
}

impl ScanFailure {
    // Keep the next step ahead of any unbounded, localized OS diagnostic.
    fn message(&self) -> &'static str {
        match self {
            Self::Start(_) => {
                "Recovery: scan failed to start. Open the original to check snapshots."
            }
            Self::Interrupted => {
                "Recovery: scan stopped unexpectedly. Open the original to check snapshots."
            }
        }
    }
}

#[derive(Default)]
pub struct State {
    #[cfg(feature = "workspace-experimental")]
    examples: Option<examples::Browser>,
    #[cfg(feature = "workspace-experimental")]
    review: review::State,
    #[cfg(feature = "workspace-experimental")]
    pins: Vec<Option<review::Pin>>,
    /// Lazily peeked metadata per project path; `None` means unreadable.
    peeks: BTreeMap<PathBuf, Option<Peek>>,
    queue: VecDeque<PathBuf>,
    /// Verified per-project recovery offers, newest first — validated on the
    /// scan worker for identity, generation, contents and staleness.
    pub recovery: Vec<RecentOffer>,
    /// Hide automatic offers until next launch. A deliberate lookup can
    /// still offer the chosen project's checkpoint again.
    pub recovery_dismissed: bool,
    scan: Option<ScanWorker>,
    // An explicit lookup reuses the worker slot, never the recent-project list.
    lookup: Option<Lookup>,
    // A session notice can change again before Welcome even paints this frame.
    // Retain the one-shot outcome until Welcome closes.
    scan_error: Option<ScanFailure>,
    #[cfg(test)]
    spawn: Option<ScanSpawn>,
    scan_started: bool,
}

impl State {
    pub fn queue(&mut self, path: PathBuf) {
        if !self.peeks.contains_key(&path) && !self.queue.contains(&path) {
            self.queue.push_back(path);
        }
    }

    pub fn peeked(&self, path: &Path) -> Option<&Peek> {
        self.peeks.get(path).and_then(Option::as_ref)
    }

    /// No metadata or recovery scan outstanding — captures and tests can rely on this
    /// rather than guessing how many frames the queue needs.
    pub fn idle(&self) -> bool {
        #[cfg(feature = "workspace-experimental")]
        if self.review.busy() || self.examples.as_ref().is_some_and(examples::Browser::busy) {
            return false;
        }
        self.queue.is_empty() && self.scan.is_none()
    }

    /// One decode per tick: the UI stays live while a long list fills in.
    pub fn tick(&mut self) -> bool {
        let mut worked = false;
        if let Some(path) = self.queue.pop_front() {
            let result = peek(&path);
            self.peeks.insert(path, result);
            worked = true;
        }
        worked
    }

    /// Start the one-shot recovery scan on a worker thread. Discovery decodes
    /// project containers — real IO that must never run in the view — so it
    /// is bounded to the recent-project paths and joined asynchronously.
    pub fn start_scan(&mut self, recents: &[PathBuf]) {
        if self.scan_started {
            return;
        }
        self.scan_started = true;
        if recents.is_empty() {
            return;
        }
        #[cfg(test)]
        let spawn_scan = self.spawn.unwrap_or(spawn_scan);
        match spawn_scan(recents.to_vec()) {
            Ok(worker) => self.scan = Some(worker),
            Err(error) => self.scan_error = Some(ScanFailure::Start(error)),
        }
    }

    pub(crate) fn can_find(&self) -> bool {
        self.scan_started && self.scan.is_none() && self.offers().is_empty()
    }

    pub(crate) fn find_original(&mut self, path: PathBuf) -> Result<(), &'static str> {
        if !self.can_find() {
            return Err("Finish the current recovery check first.");
        }
        // The history filter intentionally excludes temp directories. A user
        // may still choose a project there. The worker checks the original,
        // exact owner, project ID, generation and contents before offering it.
        if !path.is_absolute() || !crate::recents::is_project_file(&path) {
            return Err("Choose the original .rizz or .rizz.json project.");
        }
        let worker = spawn_scan(vec![path])
            .map_err(|_| "Recovery check could not start. Open the original to check snapshots.")?;
        self.scan = Some(worker);
        self.lookup = Some(Lookup::Checking);
        Ok(())
    }

    /// Join the scan worker when it finishes. True means the outcome changed and
    /// the memoized welcome subtree must repaint. A panicking worker is not
    /// fatal: recovery is a safety net, never a startup blocker.
    pub fn collect_scan(&mut self) -> bool {
        let finished = self.scan.as_ref().is_some_and(|s| s.is_finished());
        if !finished {
            return false;
        }
        if let Some(worker) = self.scan.take() {
            match worker.join() {
                Ok(scan) => {
                    let offers = scan.offers;
                    #[cfg(feature = "workspace-experimental")]
                    {
                        self.pins = scan.pins;
                    }
                    if matches!(self.lookup, Some(Lookup::Checking)) {
                        self.lookup = Some(if offers.is_empty() {
                            Lookup::Empty
                        } else {
                            Lookup::Offered
                        });
                        self.recovery_dismissed = false;
                    }
                    self.recovery = offers;
                }
                Err(_) if self.lookup.is_some() => self.lookup = Some(Lookup::Interrupted),
                Err(_) => self.scan_error = Some(ScanFailure::Interrupted),
            }
        }
        true
    }

    /// Offers to present: everything the scan verified, unless the musician
    /// dismissed them this session.
    pub fn offers(&self) -> &[RecentOffer] {
        if self.recovery_dismissed {
            &[]
        } else {
            &self.recovery
        }
    }
}

pub(super) const NIGHT: &str = "night-market/Night Market.rizz.json";
pub(super) const GLOW: &str = "afterglow/Afterglow-Mix.rizz.json";

/// Run bundle preparation before mounting Studio, never in the view.
pub(super) fn startup_demo() -> anyhow::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    super::macos::prepare_bundle()?;
    Ok(examples_dir().join(NIGHT))
}

fn examples_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(base) = super::macos::DEMOS.get() {
        return base.clone();
    }
    // Resolution must verify content, not just directories: cargo creates an
    // empty target/debug/examples for example binaries, which must not shadow
    // the real tree. Packaged layouts ship examples beside the executable;
    // development runs fall back to the source tree.
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("examples")))
        .filter(|base| base.join(NIGHT).is_file())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples"))
}

pub fn demo_projects() -> Vec<(String, PathBuf, &'static str)> {
    let base = examples_dir();
    let mut out = Vec::new();
    if !base.join(NIGHT).is_file() {
        return out;
    }
    out.push((
        "Night Market".to_string(),
        base.join(NIGHT),
        "The flagship listening-tour project — a full produced arrangement.",
    ));
    let glow = base.join(GLOW);
    if glow.is_file() {
        out.push((
            "Afterglow".to_string(),
            glow,
            "A smaller mixed session — quick to explore, easy to remix.",
        ));
    }
    out
}

fn card_key(prefix: &str, i: usize) -> String {
    format!("{prefix}-{i}")
}

// A dirty confirmation mounts over Welcome; cancelling must return to the
// same offers. Media Recovery, on the other hand, replaces Welcome.
fn open_project(s: &mut Studio, tx: &mut Tx, path: PathBuf) {
    request_open(s, tx, Transition::Open(path));
}

fn request_open(s: &mut Studio, tx: &mut Tx, action: Transition) {
    if s.prompt.is_some() || s.welcome.is_none() || s.project_path.active() {
        return;
    }
    s.request(action, tx);
    if s.page == crate::Page::Relink && s.prompt.is_none() {
        s.welcome = None;
        tx.instant();
    }
}

fn recover(s: &mut Studio, tx: &mut Tx, index: usize, checkpoint: &Path) {
    let Some(w) = &s.welcome else { return };
    #[cfg(feature = "workspace-experimental")]
    if w.review.active() {
        return;
    }
    if w.offers()
        .get(index)
        .is_some_and(|o| o.checkpoint == checkpoint)
    {
        open_project(s, tx, checkpoint.to_owned());
    }
}

/// Render the recents list rows into `parent`, returning the updated parent.
/// Rows show genuine peeked metadata when available, the path otherwise.
#[allow(clippy::too_many_arguments)]
fn recent_rows(
    s: &Studio,
    p: &Palette,
    x: f32,
    y0: f32,
    width: f32,
    row_h: f32,
    max_rows: usize,
) -> Vec<El> {
    let u = p.scale;
    let mut rows = Vec::new();
    let welcome = s.welcome.as_ref();
    let entries: Vec<_> = s.layout.recents.entries.iter().take(max_rows).collect();
    for (i, entry) in entries.iter().enumerate() {
        let y = y0 + row_h * i as f32;
        let exists = entry.path.is_file();
        // Save As keeps the embedded title. Never replace a sibling's
        // filename when its metadata arrives, even if both titles match.
        let peek = welcome
            .and_then(|w| w.peeked(&entry.path))
            .filter(|_| exists);
        let (name, title) = labels::project(&entry.path, peek.map(|meta| meta.title.as_str()));
        let folder = labels::folder(&entry.path, entries.iter().map(|peer| peer.path.as_path()));
        let identity = title
            .as_ref()
            .map_or_else(|| name.clone(), |t| format!("{name}  ·  Title: {t}"));
        let text_w = (width - 84. * u).max(0.);
        let ink = if exists { p.ink } else { p.dim };
        let mut row = el()
            .key(card_key("welcome-recent", i))
            .role("button")
            .label(format!(
                "Open {identity}{}{} — {}",
                if entry.pinned { ", pinned" } else { "" },
                if exists { "" } else { " (file missing)" },
                entry.path.to_string_lossy()
            ))
            .help(format!("{identity}\n{}", entry.path.display()))
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .press_on_return()
            .size(width, row_h - 6. * u)
            .radius(6. * u)
            .fill(p.panel)
            .hover_fill(p.bg)
            .child(
                p.label(
                    format!("{} {}", if entry.pinned { "★" } else { " " }, name),
                    15.,
                    620.,
                    ink,
                )
                .key(card_key("welcome-recent-name", i))
                .size(text_w, 20. * u)
                .truncate_middle()
                .absolute(12. * u, 8. * u),
            );
        if let Some(peek) = peek {
            let modified = crate::projmeta::display_modified(&entry.path, &peek.modified_utc);
            let facts = format!(
                "{}{}{:.0} BPM · {} tracks · {} bars{}{}",
                folder.map(|dir| format!("{dir}  ·  ")).unwrap_or_default(),
                title
                    .map(|t| format!("Title: {t}  ·  "))
                    .unwrap_or_default(),
                peek.tempo_bpm,
                peek.track_count,
                peek.length_bars,
                if modified.is_empty() {
                    String::new()
                } else {
                    format!("  ·  {modified}")
                },
                if peek.interchange {
                    "  ·  demo format"
                } else {
                    ""
                },
            );
            row = row.child(
                p.label(facts, 12., 500., p.dim)
                    .key(card_key("welcome-recent-details", i))
                    .size(text_w, 17. * u)
                    .truncate()
                    .absolute(12. * u, 30. * u),
            );
        } else {
            let location = folder.unwrap_or_else(|| {
                entry
                    .path
                    .parent()
                    .unwrap_or(Path::new(""))
                    .display()
                    .to_string()
            });
            let path_text = if exists {
                location
            } else {
                format!("Missing — {location}")
            };
            row = row.child(
                p.label(path_text, 11., 450., p.dim)
                    .size(text_w, 14. * u)
                    .truncate()
                    .absolute(12. * u, 30. * u),
            );
        }
        let path = entry.path.clone();
        row = row.on_press(move |s: &mut Studio, tx: &mut Tx| {
            if path.is_file() {
                open_project(s, tx, path.clone());
            } else {
                crate::session::locate(s, tx, path.clone());
            }
        });
        rows.push(row.absolute(x, y));
        // Pin and remove are small siblings drawn over the row's right edge —
        // nested buttons inside the row would fight over hit-testing.
        let pin_path = entry.path.clone();
        let pinned = entry.pinned;
        let pin_key = format!("welcome-pin-{i}");
        rows.push(
            el().key(pin_key.clone())
                .role("button")
                .label(if pinned {
                    "Unpin this project".to_string()
                } else {
                    "Pin this project".to_string()
                })
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .press_on_return()
                .size(26. * u, 26. * u)
                .center()
                .radius(4. * u)
                .hover_fill(p.panel)
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    s.layout.recents.set_pinned(&pin_path, !pinned);
                    s.layout.mark();
                    // Pinning re-sorts sections; keep keyboard focus on this
                    // project's pin instead of the index it used to occupy.
                    if tx.focused() == Some(pin_key.as_str())
                        && let Some(index) = s
                            .layout
                            .recents
                            .entries
                            .iter()
                            .position(|entry| entry.path.as_path() == pin_path.as_path())
                        && index != i
                    {
                        // Only the first max_rows recents render. An unpin
                        // that moves its pin past the rendered rows would
                        // otherwise focus an unmounted key; land on the row
                        // still mounted at this position instead.
                        let target = if index < max_rows {
                            format!("welcome-pin-{index}")
                        } else {
                            format!("welcome-recent-{i}")
                        };
                        tx.focus(target, true);
                    }
                })
                .child(
                    p.label(if pinned { "★" } else { "☆" }, 14., 600., p.accent)
                        .absolute(6. * u, 3. * u),
                )
                .absolute(x + width - 62. * u, y + 8. * u),
        );
        let remove_path = entry.path.clone();
        let remove_key = format!("welcome-remove-{i}");
        rows.push(
            el().key(remove_key.clone())
                .role("button")
                .label("Remove from recent projects")
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .press_on_return()
                .size(26. * u, 26. * u)
                .center()
                .radius(4. * u)
                .hover_fill(p.panel)
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    s.layout.recents.remove(&remove_path);
                    s.layout.mark();
                    // Row keys are positional. Keep keyboard focus on a
                    // surviving row rather than whatever slides into this
                    // index; an empty list returns to Open project.
                    if tx.focused() == Some(remove_key.as_str()) {
                        let remaining = s.layout.recents.entries.len();
                        let target = if remaining == 0 {
                            "welcome-open".to_owned()
                        } else {
                            format!("welcome-recent-{}", i.min(remaining - 1))
                        };
                        tx.focus(target, true);
                    }
                })
                .child(p.label("×", 16., 600., p.dim).absolute(7. * u, 2. * u))
                .absolute(x + width - 32. * u, y + 8. * u),
        );
    }
    rows
}

/// Middle-elide a display path to fit the card: enough of the tail to
/// recognize the folder, never a bleed past the Recover action.
fn elide_middle(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep_tail = max_chars / 2;
    let keep_head = max_chars - keep_tail;
    let head: String = text.chars().take(keep_head).collect();
    let tail: String = text
        .chars()
        .rev()
        .take(keep_tail)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

/// File modification age, not the capture time or the duration of lost work.
fn age_label(modified: std::time::SystemTime) -> String {
    let Ok(elapsed) = modified.elapsed() else {
        return "future date".into();
    };
    let secs = elapsed.as_secs();
    if secs < 90 {
        return "just now".into();
    }
    let mins = secs / 60;
    if mins < 90 {
        return format!("{mins} min ago");
    }
    let hours = mins / 60;
    if hours < 36 {
        return if hours == 1 {
            "1 hr ago".into()
        } else {
            format!("{hours} hr ago")
        };
    }
    let days = hours / 24;
    if days == 1 {
        "1 day ago".into()
    } else {
        format!("{days} days ago")
    }
}

// Keep the two halves of each line independently readable at narrow widths.
// Save As preserves project identity, but the scan compares each checkpoint
// only with its own source file. A later save elsewhere can be perfectly fine.
const RECOVERY_GUIDE: [(&str, &str); 3] = [
    (
        "Checkpoint edits differ from the source file.",
        "After Save As, it may be an earlier file.",
    ),
    (
        "Recover opens the checkpoint.",
        "The source stays unchanged. Use Save As to keep edits.",
    ),
    (
        "Dismiss keeps checkpoints on disk.",
        "Rune Backup files hold previous saves.",
    ),
];

fn narrow_recovery(modal_w: f32, u: f32) -> bool {
    modal_w < 576. * u
}

/// Recovery surface metrics: width and height of the bounded modal. The
/// surface is a deliberate modal overlay painted above the ordinary Welcome
/// content — never in-flow — so its size answers only to the logical
/// viewport, not to the notice band or the bottom strip. That is the
/// structural correction QA's arithmetic demanded: at 1024x640 under 150%
/// zoom the layout height is 426.7 units and the fixed in-flow geometry
/// left 18.2u for the entire recovery surface — less than the 22u dismiss
/// control alone — so no in-flow cap or interior scroll could ever satisfy
/// the operability rubric there.
///
/// Width: the viewport minus a comfortable margin, capped so long paths
/// elide rather than widening without bound. Height: whatever the content
/// genuinely needs — header, the simultaneous notice restated inside the
/// surface, one fixed single-offer presentation or the offer rows at their
/// natural pitch — bounded by the viewport minus a margin both sides, so
/// the surface is always fully inside the window with its header, dismiss
/// and first action visible. When offers exceed what the viewport can show,
/// the rows area shrinks and scrolls instead: every row stays reachable
/// while the chrome never moves.
fn recovery_layout(count: usize, notice_active: bool, w: f32, h: f32, u: f32) -> (f32, f32) {
    if count == 0 {
        return (0., 0.);
    }
    let modal_w = (w - 48. * u).clamp(0., 720. * u);
    let narrow = narrow_recovery(modal_w, u);
    let chrome = RECOVERY_CHROME_U
        + if notice_active { RECOVERY_NOTICE_U } else { 0. }
        + if narrow { RECOVERY_GUIDE_U } else { 0. };
    let pitch = if count == 1 || narrow {
        RECOVERY_SINGLE_U
    } else {
        RECOVERY_ROW_PITCH_U
    };
    let natural = (chrome + count as f32 * pitch) * u;
    let max_h = (h - 32. * u).max(0.);
    (modal_w, natural.min(max_h))
}

/// Only the header stays fixed. Guidance, notices and actions scroll together.
/// With a notice and eight rows the full surface still fits in 394 logical units.
const RECOVERY_HEADER_U: f32 = 40.;
const RECOVERY_BOTTOM_U: f32 = 12.;
const RECOVERY_GUIDE_U: f32 = RECOVERY_GUIDE.len() as f32 * 16.;
const RECOVERY_CHROME_U: f32 = RECOVERY_HEADER_U + RECOVERY_GUIDE_U + 6. + RECOVERY_BOTTOM_U;
/// Additional height the restated notice needs inside the modal when one
/// is active: two bounded lines at the notice band's own pitch.
const RECOVERY_NOTICE_U: f32 = 30.;
/// Stacked offers: two lines of text, controls and bottom spacing.
const RECOVERY_ACTION_TOP_U: f32 = 36.;
const RECOVERY_SINGLE_U: f32 = RECOVERY_ACTION_TOP_U + 28. + 8.;
/// Vertical pitch of one offer row in a multi-offer list.
const RECOVERY_ROW_PITCH_U: f32 = 32.;

/// The notice band's vertical slot: reserved directly under the header
/// block (which bottoms out at 94u), 31u tall. The recovery modal restates
/// an active notice inside its own surface so the warning stays accessible
/// while the modal is up.
fn notice_band_top(u: f32) -> f32 {
    95.5 * u
}

/// The scroll-bounded columns region bottom: strictly above the bottom
/// strip at every height. A floor here once guaranteed minimum column
/// height by painting into EXPLORE DEMOS / LEARN at compact sizes — an
/// overlap is never the right trade. Scrolling keeps every control
/// reachable inside whatever height genuinely remains, and when nothing
/// remains the region is empty rather than overlapping.
fn columns_region_bottom(h: f32, top: f32, u: f32) -> f32 {
    let strip_y = h - 250. * u;
    (strip_y - 18. * u - 8. * u).max(top)
}

/// Two-line word wrap for the welcome notice band: the first line takes as
/// many whole words as fit the character budget, the second takes the rest
/// (elided). Long notices — OneDrive-redirected project homes, the audio
/// fallback warning — keep their reason on line one and their retry guidance
/// visible on line two instead of losing the tail to a single-line elision.
/// Whether a key event on a focused recovery control is a deliberate
/// activation: plain Enter or a single unmodified space, never a repeat of
/// either. Rune reserves Return for rows/links/default buttons and lets an
/// overflowing scroll viewport own Space, so recovery buttons wire their own
/// activation instead of relying on global defaults — a keyboard user must
/// be able to perform the essential recovery action, not just focus it.
fn recovery_activation_key(event: &rune::KeyEvent, tx: &Tx) -> bool {
    if event.mods != rune::Mods::NONE || tx.key_repeat() {
        return false;
    }
    event.key == rune::Key::Enter || event.key == rune::Key::Text(" ".into())
}

fn wrap_notice(notice: &str, budget: usize) -> (String, Option<String>) {
    if notice.chars().count() <= budget {
        return (notice.to_owned(), None);
    }
    let mut end = 0;
    let mut last_space = None;
    for (count, (i, ch)) in notice.char_indices().enumerate() {
        if count == budget {
            break;
        }
        if ch == ' ' {
            last_space = Some(i);
        }
        end = i + ch.len_utf8();
    }
    let split = last_space.filter(|sp| *sp > budget / 2).unwrap_or(end);
    let first = notice[..split].trim_end().to_owned();
    let rest = notice[split..].trim_start();
    (first, Some(crate::art::short(rest, budget)))
}

// Either experiment can be built independently. The unfeatured shipping
// Studio keeps the package identity, including for journey captures.
const BUILD_LABEL: &str = if cfg!(any(
    feature = "workspace-experimental",
    feature = "manifold-experimental"
)) {
    "0.9.3 dev · Rune"
} else {
    concat!(env!("CARGO_PKG_VERSION"), " · Rune")
};

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32, _cx: &mut Cx<Studio>) -> El {
    #[cfg(feature = "workspace-experimental")]
    if let Some(review) = review::view(s, p, w, h, _cx) {
        return review;
    }
    let u = p.scale;
    let margin = 56. * u;
    let col_w = (w - margin * 3.) / 2.;
    // Preserve scan order and exact per-file identity, even for Save As siblings.
    let rows_data = s.welcome.as_ref().map(State::offers).unwrap_or_default();
    // The recovery surface is a deliberate modal overlay painted above all
    // of this — the ordinary Welcome layout below never moves for it. The
    // notice band owns its slot under the header and the columns keep their
    // fixed position whether or not offers exist.
    let failure = s.welcome.as_ref().and_then(|w| w.scan_error.as_ref());
    let notice = match failure.map(ScanFailure::message) {
        Some(message) if s.notice.is_empty() || s.notice == message => Cow::Borrowed(message),
        Some(message) => Cow::Owned(format!("{message} · {}", s.notice)),
        None => Cow::Borrowed(s.notice.as_str()),
    };
    let lookup_notice = match s.welcome.as_ref().and_then(|w| w.lookup.as_ref()) {
        Some(Lookup::Checking) => Some("Checking the selected project for a recovery checkpoint…"),
        Some(Lookup::Empty) => {
            Some("No newer verified checkpoint found. Check the path and access.")
        }
        Some(Lookup::Interrupted) => Some("Recovery check stopped. Try Find recovery again."),
        _ => None,
    };
    let notice = match lookup_notice {
        Some(message) if notice.is_empty() => Cow::Borrowed(message),
        Some(message) => Cow::Owned(format!("{message} · {notice}")),
        None => notice,
    };
    let notice_active = !notice.is_empty();

    let mut root = el()
        .key("welcome-screen")
        .size(w, h)
        .fill(p.bg)
        .absolute(0., 0.);

    // Header: wordmark and version.
    root = root.child(
        p.label("RizzDAW", 34. * u, 750., p.accent)
            .absolute(margin, 34. * u),
    );
    root = root.child(
        p.label("make something you love", 14., 500., p.dim)
            .absolute(margin + 4. * u, 78. * u),
    );
    root = root.child(
        p.label(BUILD_LABEL, 12., 500., p.dim)
            .key("welcome-build")
            .absolute(w - margin - 120. * u, 40. * u),
    );

    // Keep discovery above the scrolling columns even with no recent history.
    root = root.child(
        p.control("welcome-find-recovery", "Find recovery…", 136., false, |_| {})
            .help("Choose the original project to check for an autosaved checkpoint, even if it isn't in Recent Projects.")
            .disabled(!s.welcome.as_ref().is_some_and(State::can_find))
            .on_press(crate::session::find_recovery)
            .on_key(|s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx| {
                if !recovery_activation_key(event, tx) {
                    return false;
                }
                crate::session::find_recovery(s, tx);
                true
            })
            .absolute(w - margin - 316. * u, 66. * u),
    );

    // Enter studio / explore-demo dismissal, top right.
    root = root.child(
        tooltip_keys(
            p.control("welcome-enter", "Enter Studio  →", 170. * u, true, |s| {
                s.welcome = None;
            })
            .on_key(|s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx| {
                if !recovery_activation_key(event, tx) {
                    return false;
                }
                s.welcome = None;
                true
            }),
            "Close this screen and explore the loaded demo project",
            ["Esc"],
        )
        .absolute(w - margin - 170. * u, 66. * u),
    );

    // CREATE and RECENT columns live inside a scroll-bounded region between
    // the header band and the bottom strip. The welcome content is taller
    // than what fits at cramped heights — clipping plus scrolling keeps
    // every control reachable and nothing ever collides with the strip
    // below. The region never moves for recovery offers: their surface is
    // a modal overlay, not in-flow content.
    let top = 128. * u;
    let strip_y = h - 250. * u;
    let foot_y = h - 84. * u;
    let region_bottom = columns_region_bottom(h, top, u);
    // Compact mode: when the fixed two-column layout leaves no useful column
    // height (the region clamps to nothing at all below ~404 logical points),
    // the whole flow — CREATE, Open, RECENT, demos and LEARN — stacks into one
    // scrolling region above the footer. Nothing is hidden and nothing
    // overlaps: clipping plus scrolling keeps every control reachable, which
    // a zero-height region never can. Element keys, focus order and handlers
    // are identical in both modes; only positions change.
    let compact = region_bottom - top < 120. * u;
    let (region_bottom, col_w) = if compact {
        ((foot_y - 8. * u).max(top + 40. * u), w - margin * 2.)
    } else {
        (region_bottom, col_w)
    };
    let mut columns = el()
        .key("welcome-columns")
        .size(w - margin * 2., region_bottom - top)
        .scroll(ScrollSpec::default());
    columns = columns.child(p.label("CREATE", 12., 700., p.dim).absolute(0., 0.));
    let mut y = 22. * u;
    for (i, t) in templates::TEMPLATES.iter().enumerate() {
        let spec: &'static TemplateSpec = t;
        let contents = format!(
            "{} BPM · Empty audio tracks: {}",
            t.tempo,
            t.tracks
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(", ")
        );
        let card = el()
            .key(card_key("welcome-template", i))
            .role("button")
            .label(format!("New project: {} · {contents}", t.name))
            .help(contents)
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .press_on_return()
            .size(col_w, 54. * u)
            .radius(6. * u)
            .fill(p.panel)
            .hover_fill(p.bg)
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                s.pending_template = Some(spec);
                crate::session::save_dialog(s, tx, true);
            })
            .child(p.label(t.name, 15., 650., p.ink).absolute(12. * u, 8. * u))
            .child(
                p.label(t.description, 12., 450., p.dim)
                    .absolute(12. * u, 30. * u),
            );
        columns = columns.child(card.absolute(0., y));
        y += 60. * u;
    }
    columns = columns.child(
        el().key("welcome-open")
            .role("button")
            .label("Open project…")
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .press_on_return()
            .size(col_w.min(220. * u), 28. * u)
            .center()
            .radius(4. * u)
            .fill(p.panel)
            .hover_fill(p.bg)
            .on_press(|s: &mut Studio, tx: &mut Tx| crate::session::open(s, tx))
            .child(p.label("Open project…", 13., 600., p.ink))
            .absolute(0., y),
    );

    columns = columns.child(crate::session::path_button(p, false).absolute(0., y + 34. * u));

    // RECENT column — beside CREATE in the fixed layout, below it when the
    // compact single-column flow is active.
    let recent_x = margin * 2. + col_w;
    let recent_rel = if compact { 0. } else { recent_x - margin };
    let recent_top = if compact {
        y + 34. * u + 34. * u + 22. * u
    } else {
        0.
    };
    columns = columns.child(
        p.label("RECENT PROJECTS", 12., 700., p.dim)
            .absolute(recent_rel, recent_top),
    );
    if s.layout.recents.entries.is_empty() {
        columns = columns.child(
            p.label(
                "Projects you open will appear here.\nStart with a template or explore the demo below.",
                13.,
                500.,
                p.dim,
            )
            .absolute(recent_rel, recent_top + 26. * u),
        );
    } else {
        for row in recent_rows(s, p, recent_rel, recent_top + 22. * u, col_w, 62. * u, 6) {
            columns = columns.child(row);
        }
        columns = columns.child(
            el().key("welcome-clear-recents")
                .role("button")
                .label("Clear recent project history")
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .press_on_return()
                .size(130. * u, 24. * u)
                .center()
                .radius(4. * u)
                .hover_fill(p.panel)
                .on_press(|s: &mut Studio, tx: &mut Tx| {
                    s.layout.recents.clear();
                    s.layout.mark();
                    // The Clear button unmounts with the last unpinned row.
                    if s.layout.recents.entries.is_empty()
                        && tx.focused() == Some("welcome-clear-recents")
                    {
                        tx.focus("welcome-open", true);
                    }
                })
                .child(p.label("Clear history", 12., 500., p.dim))
                .absolute(recent_rel, recent_top + 22. * u + 62. * u * 6. + 4. * u),
        );
    }
    let recent_bottom = if s.layout.recents.entries.is_empty() {
        recent_top + 26. * u + 40. * u
    } else {
        recent_top + 22. * u + 62. * u * 6. + 4. * u + 24. * u
    };
    type LearnItem = (&'static str, &'static str, fn(&mut Studio, &mut Tx));
    let learn_items: [LearnItem; 3] = [
        (
            "Quick tour",
            "A two-minute guided look at the essentials",
            |s, _| {
                s.tour = Some(crate::tour::State::new());
                s.welcome = None;
            },
        ),
        (
            "Keyboard shortcuts",
            "Every shortcut in one searchable list",
            |s, _| {
                crate::commands::open(s);
                s.welcome = None;
            },
        ),
        (
            "Documentation",
            "Guides included with the application",
            |s, _| {
                crate::dock::help(s);
                s.welcome = None;
            },
        ),
    ];
    let mut flow_y = recent_bottom + 22. * u;
    let demos = demo_projects();
    if compact {
        // The fixed bottom strip has no room in this mode: demos and LEARN
        // join the single scrolling flow instead of overlapping the footer
        // or clipping past the window edge.
        if !demos.is_empty() {
            columns = columns.child(
                p.label("EXPLORE DEMOS", 12., 700., p.dim)
                    .absolute(0., flow_y),
            );
            flow_y += 22. * u;
            for (i, (name, path, blurb)) in demos.iter().enumerate() {
                let path = path.clone();
                let card = el()
                    .key(card_key("welcome-demo", i))
                    .role("button")
                    .label(format!("Open demo project {name}"))
                    .focusable(true)
                    .focus_ring(2., 1., p.accent)
                    .press_on_return()
                    .size(col_w, 54. * u)
                    .radius(6. * u)
                    .fill(p.panel)
                    .hover_fill(p.bg)
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if path.is_file() {
                            open_project(s, tx, path.clone());
                        }
                    })
                    .child(
                        p.label(name.clone(), 15., 650., p.accent)
                            .absolute(12. * u, 8. * u),
                    )
                    .child(p.label(*blurb, 12., 450., p.dim).absolute(12. * u, 30. * u));
                columns = columns.child(card.absolute(0., flow_y));
                flow_y += 60. * u;
            }
        }
        columns = columns.child(p.label("LEARN", 12., 700., p.dim).absolute(0., flow_y));
        flow_y += 22. * u;
        for (i, (name, blurb, action)) in learn_items.iter().enumerate() {
            let action = *action;
            let card = el()
                .key(card_key("welcome-learn", i))
                .role("button")
                .label(*name)
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .press_on_return()
                .size(col_w, 40. * u)
                .radius(6. * u)
                .fill(p.panel)
                .hover_fill(p.bg)
                .on_press(move |s: &mut Studio, tx: &mut Tx| action(s, tx))
                .child(p.label(*name, 14., 600., p.ink).absolute(12. * u, 4. * u))
                .child(p.label(*blurb, 11., 450., p.dim).absolute(12. * u, 22. * u));
            columns = columns.child(card.absolute(0., flow_y));
            flow_y += 46. * u;
        }
    }
    root = root.child(columns.absolute(margin, top));

    // Bottom strip: demos, learn, setup — fixed layout only. In compact mode
    // all of these already flow inside the scrolling columns region.
    if !compact {
        root = root.child(
            el().size(w - margin * 2., 1.)
                .fill(p.dim.alpha(0.4))
                .absolute(margin, strip_y - 18. * u),
        );
    }

    if !compact && (!cfg!(feature = "workspace-experimental") || col_w >= 264. * u) {
        root = root.child(
            p.label("EXPLORE DEMOS", 12., 700., p.dim)
                .absolute(margin, strip_y),
        );
    }
    #[cfg(feature = "workspace-experimental")]
    {
        let (x, y) = if strip_y < top {
            (w - 144. * u, 6. * u)
        } else {
            (margin + (col_w - 132. * u).max(0.), strip_y - 6. * u)
        };
        root = root.child(examples::button(s, p).absolute(x, y));
    }
    if !compact {
        for (i, (name, path, blurb)) in demos.iter().enumerate() {
            let path = path.clone();
            let card = el()
                .key(card_key("welcome-demo", i))
                .role("button")
                .label(format!("Open demo project {name}"))
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .press_on_return()
                .size(col_w, 54. * u)
                .radius(6. * u)
                .fill(p.panel)
                .hover_fill(p.bg)
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if path.is_file() {
                        open_project(s, tx, path.clone());
                    }
                })
                .child(
                    p.label(name.clone(), 15., 650., p.accent)
                        .absolute(12. * u, 8. * u),
                )
                .child(p.label(*blurb, 12., 450., p.dim).absolute(12. * u, 30. * u));
            root = root.child(card.absolute(margin, strip_y + 22. * u + 60. * u * i as f32));
        }
    }

    // LEARN column.
    let learn_x = recent_x;
    if !compact {
        root = root.child(
            p.label("LEARN", 12., 700., p.dim)
                .absolute(learn_x, strip_y),
        );
    }
    if !compact {
        for (i, (name, blurb, action)) in learn_items.iter().enumerate() {
            let action = *action;
            let card = el()
                .key(card_key("welcome-learn", i))
                .role("button")
                .label(*name)
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .press_on_return()
                .size(col_w, 40. * u)
                .radius(6. * u)
                .fill(p.panel)
                .hover_fill(p.bg)
                .on_press(move |s: &mut Studio, tx: &mut Tx| action(s, tx))
                .child(p.label(*name, 14., 600., p.ink).absolute(12. * u, 4. * u))
                .child(p.label(*blurb, 11., 450., p.dim).absolute(12. * u, 22. * u));
            root = root.child(card.absolute(learn_x, strip_y + 22. * u + 46. * u * i as f32));
        }
    }

    // A session notice — for example the new-project refusal when the
    // project home cannot be created — must stay visible on the welcome
    // screen too: the studio footer that ordinarily carries it is not
    // rendered here, and an invisible refusal reads as a dead button.
    // The slot is reserved, measured and bounded: the band between the
    // header block (Enter Studio bottoms out at 94u) and the column headers
    // (at 128u) is free across the full width at every window size, unlike
    // the footer strip where the LEARN cards end a few points above it.
    // The text elides against the actual window width — OneDrive-redirected
    // project homes and the longer audio warnings run long — keeping the
    // reason and the retry guidance readable rather than clipping mid-glyph
    // off the window edge.
    if notice_active {
        let band_w = w - margin * 2.;
        let budget = ((band_w - 16. * u) / (12. * 0.62 * u)).max(12.) as usize;
        let (line1, line2) = wrap_notice(&notice, budget);
        let band = el()
            .key("welcome-notice")
            .size(band_w, 31. * u)
            .radius(5. * u)
            .fill(p.panel)
            .child(
                p.label(line1, 12., 600., p.accent)
                    .key("welcome-notice-first")
                    .absolute(10. * u, 2.5 * u),
            );
        let band = if let Some(second) = line2 {
            band.child(
                p.label(second, 12., 600., p.accent)
                    .key("welcome-notice-second")
                    .absolute(10. * u, 15.5 * u),
            )
        } else {
            band
        };
        let band = match failure {
            Some(ScanFailure::Start(error)) => band.help(format!("{notice}\n{error}")),
            Some(ScanFailure::Interrupted) => band.help(notice.to_string()),
            None => band,
        };
        root = root.child(band.absolute(margin, notice_band_top(u)));
    }
    // Footer: startup behavior + audio status.
    let behavior = s.layout.startup;
    root = root.child(
        p.label(
            format!("Startup: {} — click to change", behavior.name()),
            13.,
            550.,
            p.dim,
        )
        .absolute(margin, foot_y + 8. * u),
    );
    root = root.child(
        p.control(
            "welcome-startup-next",
            behavior.name(),
            200. * u,
            false,
            |s| {
                s.layout.startup = s.layout.startup.next();
                s.layout.mark();
            },
        )
        .absolute(margin, foot_y + 28. * u),
    );

    let audio = if s.null {
        "No audio device — playback is silent"
    } else {
        "Audio device ready"
    };
    root = root.child(
        p.label(audio, 13., 550., if s.null { p.accent } else { p.dim })
            .absolute(recent_x, foot_y + 8. * u),
    );
    root = root.child(
        p.control(
            "welcome-audio-settings",
            "Audio settings…",
            200. * u,
            false,
            |s| {
                s.welcome = None;
                s.switch(crate::session::Page::Settings);
            },
        )
        .absolute(recent_x, foot_y + 28. * u),
    );
    // Recovery surface: a deliberate bounded modal painted above all ordinary
    // Welcome content — never in-flow, so the notice band, columns and bottom
    // strip keep their fixed positions and none of them can ever collide with
    // it. The dimmed backdrop makes the modality visually deliberate and the
    // modal primitive keeps the background inert: no pointer, wheel or
    // keyboard input reaches the obscured controls, focus is trapped inside
    // the surface while it is open, and closing returns focus to the Welcome
    // content. Dismissal is session-scoped and never touches disk — every
    // checkpoint stays exactly where it is. Clicking outside does NOT dismiss:
    // the offers surface is the only place a musician can act on unsaved work,
    // so losing it to a stray click would be worse than the convenience.
    if !rows_data.is_empty() {
        let count = rows_data.len();
        let single = count == 1;
        let (modal_w, modal_h) = recovery_layout(count, notice_active, w, h, u);
        let pad = 18. * u;
        let content_top = RECOVERY_HEADER_U * u;
        let body_h = (modal_h - content_top - RECOVERY_BOTTOM_U * u).max(0.);
        let body_w = (modal_w - pad * 2.).max(0.);
        let narrow = narrow_recovery(modal_w, u);

        // Shared dismissal path for the Dismiss control and the modal's own
        // Escape handling: session-scoped (checkpoints untouched) with
        // explicit focus restoration to the Enter Studio control — the
        // modal machinery's automatic return covers the focused case, this
        // the unfocused fallback. Successful Recover deliberately owns its
        // own focus instead, so it never goes through here.
        fn dismiss_recovery(s: &mut Studio, tx: &mut Tx) {
            if let Some(welcome) = &mut s.welcome {
                welcome.recovery_dismissed = true;
                if matches!(welcome.lookup, Some(Lookup::Offered)) {
                    tx.focus("welcome-find-recovery", true);
                    return;
                }
            }
            s.recovery.dismiss();
            tx.focus("welcome-enter", true);
        }

        let title = if single {
            "Recovery · 1 autosave checkpoint".to_owned()
        } else {
            format!("Recovery · {count} autosave checkpoints")
        };
        let mut dialog = el()
            .key("welcome-recovery")
            .role("dialog")
            .label(title.clone())
            .modal_tx(false, dismiss_recovery)
            .size(modal_w, modal_h)
            .fill(p.panel)
            .radius(8. * u)
            .border(1., p.accent);

        // Fixed header: title and the always-visible dismiss control. Neither
        // ever scrolls — the body below them carries everything variable.
        let dismiss_w = (82. * u).min(body_w);
        let title_w = (body_w - dismiss_w - 8. * u).max(0.);
        dialog = dialog.child(
            p.label(title, 14.5, 650., p.accent)
                .key("welcome-recovery-title")
                .size(title_w, 18. * u)
                .truncate()
                .absolute(pad, 11. * u),
        );
        dialog = dialog.child(
            el().key("welcome-recovery-dismiss")
                .role("button")
                .label("Dismiss recovery offers for this session")
                .help("Escape hides these offers without deleting any files. Use Find recovery to check a source again.")
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .size(dismiss_w, 24. * u)
                .center()
                .radius(4. * u)
                .fill(p.grid)
                .hover_fill(p.bg)
                .on_press(dismiss_recovery)
                .on_key(|s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx| {
                    if !recovery_activation_key(event, tx) {
                        return false;
                    }
                    dismiss_recovery(s, tx);
                    true
                })
                .child(p.label("Dismiss", 12., 600., p.ink))
                .absolute(modal_w - pad - dismiss_w, 8. * u),
        );

        // The body: everything below the fixed header in one scroll viewport.
        // At natural size nothing scrolls — every control is simply visible —
        // and when the viewport is too short for every offer the rows scroll
        // inside it while the header holds still.
        let mut body = el()
            .key("welcome-recovery-body")
            .size(body_w, body_h)
            .scroll(ScrollSpec::default());
        let mut body_y = 0.;
        let text_w = (body_w - 8. * u).max(0.);
        for (i, (first, second)) in RECOVERY_GUIDE.into_iter().enumerate() {
            let lines = if narrow {
                [Some(first.into()), Some(second.into())]
            } else {
                [Some(format!("{first} {second}")), None]
            };
            for (j, line) in lines.into_iter().flatten().enumerate() {
                body = body.child(
                    p.label(line, 12., 500., p.ink)
                        .key(format!("welcome-recovery-guide-{i}-{j}"))
                        .size(text_w, 16. * u)
                        .truncate()
                        .absolute(0., body_y),
                );
                body_y += 16. * u;
            }
        }
        body_y += 6. * u;
        // An active notice is restated inside the surface with the same
        // bounded two-line wrap as the band behind it — the warning stays
        // accessible while the modal is up instead of being hidden by it.
        if notice_active {
            let budget = ((body_w - 8. * u) / (12. * 0.62 * u)).max(12.) as usize;
            let (first, second) = wrap_notice(&notice, budget);
            body = body.child(
                p.label(first, 12., 550., p.dim)
                    .size(text_w, 14. * u)
                    .truncate()
                    .absolute(0., body_y),
            );
            if let Some(rest) = second {
                body = body.child(
                    p.label(rest, 12., 550., p.dim)
                        .size(text_w, 14. * u)
                        .truncate()
                        .absolute(0., body_y + 14. * u),
                );
            }
            body_y += RECOVERY_NOTICE_U * u;
        }

        // A compact list reserves the action column before eliding either
        // label. Stack controls below the text for a solo or narrow offer.
        let stacked = single || narrow;
        let row_pitch = if stacked {
            RECOVERY_SINGLE_U
        } else {
            RECOVERY_ROW_PITCH_U
        } * u;
        let action_y = if stacked { RECOVERY_ACTION_TOP_U } else { 1. } * u;
        let action_x = if stacked { 8. * u } else { body_w - 104. * u };
        let detail_w = if stacked {
            (body_w - 16. * u).max(0.)
        } else {
            action_x
                - if cfg!(feature = "workspace-experimental") {
                    122.
                } else {
                    16.
                } * u
        };
        let mut list = el()
            .key("welcome-recover-list")
            .size(body_w, count as f32 * row_pitch);
        for (i, row) in rows_data.iter().enumerate() {
            // Keep the extension and the identifying tail (e.g. "- Copy.rizz").
            // Use only metadata already peeked for Recents. Explicit recovery
            // can also find files outside history and must not force a read.
            let title = s
                .welcome
                .as_ref()
                .and_then(|w| w.peeked(&row.source))
                .map(|meta| meta.title.as_str());
            let (file, _) = labels::project(&row.source, title);
            let name = elide_middle(&file, ((detail_w / u - 64.) / 13.).max(0.) as usize);
            let age = age_label(row.modified);
            let modified = labels::utc(row.modified);
            let mut detail = format!("Checkpoint modified · {age}");
            if let Some(dir) = labels::folder(
                &row.source,
                rows_data.iter().map(|peer| peer.source.as_path()),
            ) {
                detail = format!("{dir} · Checkpoint modified {age}");
            } else if detail_w >= 400. * u {
                detail.push_str(&format!(" · {modified}"));
            }
            let key = if single {
                "welcome-recover-open".to_owned()
            } else {
                format!("welcome-recover-open-{i}")
            };
            let checkpoint = row.checkpoint.clone();
            let key_checkpoint = checkpoint.clone();
            let mut open = el()
                .key(key)
                .role("button")
                .label(format!(
                    "Recover checkpoint for source {}. Checkpoint modified: {modified} ({age}).",
                    row.source.display()
                ))
                .help(format!(
                    "Open the checkpoint for {file}, modified {modified}. Use Save As to keep the edits in a new file."
                ))
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .size(96. * u, 28. * u)
                .center()
                .radius(4. * u)
                .fill(p.accent)
                .hover_fill(p.ink)
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    recover(s, tx, i, &checkpoint);
                })
                .on_key(move |s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx| {
                    if !recovery_activation_key(event, tx) {
                        return false;
                    }
                    recover(s, tx, i, &key_checkpoint);
                    true
                })
                .child(p.label("Recover", 12., 650., p.bg));
            if i == 0 {
                open = open.autofocus();
            }
            list = list.child(
                el().key(format!("welcome-recover-row-{i}"))
                    .size(body_w, row_pitch - 2. * u)
                    .radius(4. * u)
                    .hover_fill(p.bg)
                    .child(
                        p.label(format!("Source: {name}"), 13., 600., p.ink)
                            .key(format!("welcome-recovery-source-{i}"))
                            .help(row.source.display().to_string())
                            .size(detail_w, 15. * u)
                            .truncate()
                            .absolute(8. * u, 0.),
                    )
                    .child(
                        p.label(detail, 11.5, 500., p.dim)
                            .key(format!("welcome-recovery-checkpoint-{i}"))
                            .help(format!(
                                "Checkpoint modified: {modified}\n{}",
                                row.checkpoint.display()
                            ))
                            .size(detail_w, 14. * u)
                            .truncate()
                            .absolute(8. * u, 15. * u),
                    )
                    .child(open.absolute(action_x, action_y))
                    .absolute(0., i as f32 * row_pitch),
            );
        }
        body = body.child(list.absolute(0., body_y));
        // Keep all direct Recover actions consecutive in the Tab ring.
        #[cfg(feature = "workspace-experimental")]
        for i in 0..count {
            let x = if stacked {
                action_x + 104. * u
            } else {
                action_x - 106. * u
            };
            body = body.child(
                review::button(s, p, i).absolute(x, body_y + i as f32 * row_pitch + action_y),
            );
        }
        dialog = dialog.child(body.absolute(pad, content_top));

        // The modal layer: full-viewport dimmed backdrop painted after —
        // therefore above — every ordinary Welcome control, with the bounded
        // surface explicitly centered inside it. Absolute placement rather
        // than measured centering: the dialog's children are all absolutely
        // positioned, so its intrinsic measurement is meaningless and
        // measurement-based centering would push it off-centre.
        let modal_x = ((w - modal_w) / 2.).max(0.);
        let modal_y = ((h - modal_h) / 2.).max(0.);
        root = root.child(
            el().key("welcome-recovery-overlay")
                .absolute(0., 0.)
                .size(w, h)
                .fill(p.bg.alpha(0.72))
                .child(dialog.absolute(modal_x, modal_y)),
        );
    }

    #[cfg(feature = "workspace-experimental")]
    if let Some(dialog) = examples::view(s, p, w, h) {
        root = root.child(dialog);
    }
    root
}

/// Poll hook: incrementally fill metadata and drive the recovery scan worker.
pub fn poll(s: &mut Studio) -> bool {
    // Native chooser, manual path and confirmed dirty transitions complete
    // outside Welcome callbacks. Reveal the same repair page in those cases.
    if s.page == crate::Page::Relink && s.prompt.is_none() && !s.project_path.active() {
        return s.welcome.take().is_some();
    }
    #[cfg(feature = "workspace-experimental")]
    let interrupted = review::interrupt_stale(s);
    let Some(welcome) = &mut s.welcome else {
        return false;
    };
    let mut dirty = welcome.tick();
    let had_error = welcome.scan_error.is_some();
    if !welcome.scan_started {
        let paths: Vec<PathBuf> = s
            .layout
            .recents
            .entries
            .iter()
            .map(|e| e.path.clone())
            .collect();
        welcome.start_scan(&paths);
        // With no recents there is no worker completion to enable Find.
        dirty |= paths.is_empty();
    }
    dirty |= welcome.collect_scan();
    if !had_error && let Some(error) = &welcome.scan_error {
        if s.notice.is_empty() {
            s.notice = error.message().into();
        }
        dirty = true;
    }
    if dirty {
        // Queue any recents not yet peeked.
        for entry in &s.layout.recents.entries {
            welcome.queue(entry.path.clone());
        }
    }
    // Review only invalidates the view; never enqueue UI-thread peeks for it.
    #[cfg(feature = "workspace-experimental")]
    {
        dirty |= interrupted | welcome.review.poll();
        dirty |= examples::poll(s);
    }
    dirty
}

#[cfg(all(test, feature = "workspace-experimental"))]
#[path = "welcome/example_tests.rs"]
mod example_tests;

#[cfg(test)]
#[path = "welcome/frontend_a11y_tests.rs"]
mod frontend_a11y_tests;

#[cfg(test)]
mod tests {
    use super::{
        RECOVERY_CHROME_U, RECOVERY_NOTICE_U, RECOVERY_ROW_PITCH_U, RECOVERY_SINGLE_U,
        columns_region_bottom, notice_band_top, recovery_layout,
    };
    use crate::{Controller, Score, Studio, view};
    use rune::{Env, Runtime};
    use std::path::PathBuf;

    fn demo_studio() -> Studio {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        Studio::new(Score::load(&source, true).expect("demo loads"))
    }

    // A build checkout (and its target/) can itself live under TMPDIR.
    // Exercise real Recents admission in a child with a private profile and
    // a scratch directory *beside* the projects, never by bypassing the filter.
    macro_rules! recent_case {
        ($name:ident, $run:ident) => {
            #[test]
            fn $name() -> anyhow::Result<()> {
                isolated_scan(stringify!($name), |_| $run())
            }
        };
    }

    fn iso_root(name: &str) -> PathBuf {
        let root = std::env::current_dir()
            .unwrap()
            .join(format!("welcome-test-{name}"));
        assert!(
            !root.starts_with(std::env::temp_dir()),
            "recent fixture is transient: {root:?}"
        );
        root
    }

    fn assert_build_label(rt: &Runtime<Studio>) {
        let elements = rt.elements();
        let build = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("welcome-build"))
            .expect("Welcome build identity");
        let expected = if cfg!(feature = "workspace-experimental")
            || cfg!(feature = "manifold-experimental")
        {
            "0.9.3 dev · Rune"
        } else {
            concat!(env!("CARGO_PKG_VERSION"), " · Rune")
        };
        assert_eq!(build.text.as_deref(), Some(expected));
        assert_eq!(
            elements
                .iter()
                .filter(|e| e
                    .text
                    .as_deref()
                    .is_some_and(|text| text.ends_with(" · Rune")))
                .count(),
            1
        );
    }

    #[test]
    fn welcome_renders_and_enter_dismisses() -> anyhow::Result<()> {
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("welcome-screen").is_some(), "welcome must render");
        assert_build_label(&rt);
        assert!(rt.find("welcome-enter").is_some());
        rt.click("welcome-enter");
        rt.frame(0.016);
        assert!(
            rt.find("welcome-screen").is_none(),
            "entering must dismiss the welcome screen"
        );
        assert!(rt.find("studio").is_some(), "studio chrome returns");
        Ok(())
    }
    #[test]
    fn no_demo_enter_studio_center_and_keyboard() -> anyhow::Result<()> {
        isolated_scan("no_demo_enter_studio_center_and_keyboard", |root| {
            let placeholder = root.join("New Project.rizz");
            for resized in [false, true] {
                for keyboard in [false, true] {
                    let mut studio = Studio::new(Score::welcome_blank(&placeholder)?);
                    studio.welcome = Some(crate::welcome::State::default());
                    let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
                    rt.poll = Some(crate::poll);
                    settle_recents(&mut rt);
                    if resized {
                        rt.set_viewport((1024., 720.), 1.25);
                    }
                    rt.frame(0.016);
                    rt.settle_all();
                    rt.frame(0.016);
                    assert!(rt.find("welcome-screen").is_some());
                    assert!(rt.find("welcome-recovery").is_none());
                    let rect = rt
                        .elements()
                        .iter()
                        .find(|e| e.key.as_deref() == Some("welcome-enter"))
                        .expect("presented Enter Studio button")
                        .rect;
                    let [left, top, width, height] = rect;
                    assert!(width > 0. && height > 0.);
                    let (x, y) = (left + width / 2., top + height / 2.);
                    let (w, h) = rt.viewport();
                    assert!((0.0..w).contains(&x) && (0.0..h).contains(&y));
                    if keyboard {
                        rt.update(|_, tx| tx.focus("welcome-enter", true));
                        rt.frame(0.016);
                        assert_eq!(rt.presented_focus_key(), Some("welcome-enter"));
                        press_key(&mut rt, rune::Key::Enter);
                    } else {
                        // Use the full button center, even if clipping changes the click helper's point.
                        rt.pointer_move(x, y);
                        rt.frame(0.016);
                        rt.pointer_down(x, y);
                        rt.frame(0.016);
                        rt.pointer_up(x, y);
                        rt.frame(0.016);
                    }
                    assert!(
                        rt.state.welcome.is_none(),
                        "keyboard={keyboard} resized={resized} {rect:?}"
                    );
                    assert!(rt.find("welcome-screen").is_none());
                    assert!(rt.find("studio").is_some());
                    assert_eq!(rt.state.song.ctl.source(), placeholder.as_path());
                    assert!(!rt.state.song.ctl.undo_stack().is_dirty());
                    assert!(!placeholder.try_exists()?);
                }
            }
            Ok(())
        })
    }

    /// Produce a checkpoint through the real writer: open the project, edit,
    /// snapshot, and wait for the worker's file to land beside the project.
    /// Tests must never fabricate the internal filename format.
    fn genuine_checkpoint(project: &std::path::Path, tempo: f64) -> anyhow::Result<PathBuf> {
        use rizzdaw_rune::controller::recovery::Recovery;
        let mut ctl = Controller::open(project, true)?;
        ctl.set_tempo(tempo)?;
        let mut recovery = Recovery::default();
        // Generations embed real time: only a checkpoint written after this
        // marker belongs to this edit — earlier generations of the same
        // project may already exist beside it.
        let marker = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        anyhow::ensure!(
            recovery.snapshot(&ctl)?,
            "snapshot must accept a dirty edit"
        );
        let dir = project.parent().unwrap().to_path_buf();
        let owner = project.file_name().unwrap().to_string_lossy().to_string();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let _ = recovery.tick(&ctl);
            let fresh = std::fs::read_dir(&dir)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let name = p.file_name().unwrap().to_string_lossy().to_string();
                    name.starts_with(&format!("{owner}.rune_")) && name.ends_with(".rizz")
                })
                .find(|p| embedded_time(p) >= marker);
            if let Some(found) = fresh {
                return Ok(found);
            }
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "checkpoint writer never produced a file"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Parse the embedded generation time out of a genuine checkpoint name —
    /// tests use this only to craft ordering controls, never to validate.
    fn embedded_time(checkpoint: &std::path::Path) -> u128 {
        let stem = checkpoint
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let suffix = stem.rsplit(".rune_").next().unwrap().to_string();
        let mut fields = suffix.split('_');
        let _id = fields.next().unwrap();
        fields.next().unwrap().parse().unwrap()
    }

    fn settle_recents(rt: &mut Runtime<Studio>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            rt.frame(0.016);
            let w = rt
                .state
                .welcome
                .as_ref()
                .expect("scan must leave Welcome open");
            assert!(w.scan_error.is_none(), "unexpected recovery worker failure");
            if w.scan_started && w.idle() {
                // Present the retained tree after the host consumed the result.
                rt.frame(0.016);
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "recent scan did not settle"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Deliver a key through the shipped capture hook first, then Rune's
    /// focused-control routing, exactly as the Studio binary does.
    fn press_key(rt: &mut Runtime<Studio>, key: rune::Key) {
        let event = rune::KeyEvent {
            key,
            mods: rune::Mods::default(),
        };
        let mut captured = false;
        rt.update(|s, tx| captured = crate::studio_key_capture(s, &event.clone(), tx));
        if !captured {
            rt.key(event.clone());
        }
        rt.key_up(event);
        rt.frame(0.016);
    }

    #[test]
    fn recovery_scan_spawn_failure_is_visible() -> anyhow::Result<()> {
        scan_failure(
            "recovery_scan_spawn_failure_is_visible",
            |_| Err(std::io::Error::other("long diagnostic ".repeat(80))),
            "scan failed to start",
            "",
        )
    }

    #[test]
    fn recovery_scan_panicked_worker_is_visible() -> anyhow::Result<()> {
        scan_failure(
            "recovery_scan_panicked_worker_is_visible",
            |_| std::thread::Builder::new().spawn(|| panic!("injected scan panic")),
            "scan stopped unexpectedly",
            "Audio unavailable",
        )
    }

    fn isolated_scan(
        test: &str,
        run: impl FnOnce(&std::path::Path) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        isolated_case(&format!("welcome::tests::{test}"), run)
    }

    pub(super) fn isolated_case(
        test: &str,
        run: impl FnOnce(&std::path::Path) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        use std::{env, fs, process::Command};

        // Studio::new starts the browser before paths can be redirected. Isolate
        // the whole mounted test, without changing the test runner's environment.
        const CHILD: &str = "RIZZ_TEST_WELCOME_SCAN_ROOT";
        if env::var_os(CHILD).is_none() {
            let dir = env::temp_dir().join(format!("welcome-scan-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&dir)?;
            let root = rizz_persist::paths::canonical_path(&dir)?;
            let tmp = root.join("tmp");
            fs::create_dir(&tmp)?;
            let result = Command::new(env::current_exe()?)
                .current_dir(&root)
                .arg("--exact")
                .arg(test)
                .env(CHILD, &root)
                .envs(["TMPDIR", "TMP", "TEMP"].map(|k| (k, &tmp)))
                .envs(
                    [
                        "HOME",
                        "USERPROFILE",
                        "LOCALAPPDATA",
                        "APPDATA",
                        "XDG_DATA_HOME",
                        "XDG_CONFIG_HOME",
                    ]
                    .map(|k| (k, &root)),
                )
                .status();
            let ran = root.join("passed").is_file();
            let _ = fs::remove_dir_all(dir);
            anyhow::ensure!(result?.success() && ran, "{test} did not pass in isolation");
            return Ok(());
        }
        let root = env::current_dir()?;
        anyhow::ensure!(env::var_os(CHILD).as_deref() == Some(root.as_os_str()));
        anyhow::ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
        anyhow::ensure!(env::temp_dir() == root.join("tmp"));
        run(&root)?;
        fs::write(root.join("passed"), [])?;
        Ok(())
    }

    fn scan_failure(
        test: &str,
        spawn: super::ScanSpawn,
        reason: &str,
        prior: &str,
    ) -> anyhow::Result<()> {
        isolated_scan(test, |root| scan_failure_in(root, spawn, reason, prior))
    }

    fn scan_failure_in(
        root: &std::path::Path,
        spawn: super::ScanSpawn,
        reason: &str,
        prior: &str,
    ) -> anyhow::Result<()> {
        use std::fs;
        use std::time::{Duration, Instant};

        let project = Controller::create(&root.join("Song.rizz"))?;
        let original = fs::read(&project)?;
        let backdrop = Controller::create(&root.join("Backdrop.rizz"))?;
        let mut studio = Studio::new(Score::load(&backdrop, true)?);
        studio.ui_zoom = 1.;
        studio.layout.recents.record(&project);
        studio.notice = prior.into();
        studio.welcome = Some(super::State {
            spawn: Some(spawn),
            ..Default::default()
        });
        let mut rt = Runtime::new(studio, view, (640., 400.), Env::new(true, 1.));
        rt.frame(0.);
        assert_eq!(presented_notice(&rt), prior);
        rt.poll = Some(crate::poll);
        let expected = format!("Recovery: {reason}. Open the original to check snapshots.");
        let limit = Instant::now() + Duration::from_secs(10);
        loop {
            rt.frame(0.16);
            let welcome = rt.state.welcome.as_ref().unwrap();
            if welcome.scan_error.is_some() {
                // The scan result itself must repaint, not a later metadata tick.
                let text = presented_notice(&rt);
                assert!(
                    text.starts_with(&expected) && text.contains(prior),
                    "{text}"
                );
            }
            if welcome.scan_started && welcome.idle() {
                break;
            }
            anyhow::ensure!(Instant::now() < limit, "scan never settled");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            rt.state.notice,
            if prior.is_empty() { &expected } else { prior }
        );
        assert!(rt.state.welcome.as_ref().unwrap().scan_error.is_some());
        assert!(rt.find("welcome-notice").is_some());
        assert!(rt.find("welcome-recovery").is_none());
        assert!(rt.state.welcome.as_ref().unwrap().offers().is_empty());

        // A later session update cannot erase the warning or be overwritten by
        // a repeated scan failure. Welcome stays usable and the source untouched.
        rt.update(|s, _| s.notice = "Output changed".into());
        rt.frame(0.16);
        assert_eq!(rt.state.notice, "Output changed");
        assert_eq!(
            presented_notice(&rt),
            format!("{expected} · Output changed")
        );
        assert!(!super::poll(&mut rt.state));
        rt.click("welcome-enter");
        rt.frame(0.16);
        assert!(rt.find("welcome-screen").is_none());
        assert_eq!(fs::read(project)?, original);
        Ok(())
    }

    fn presented_notice(rt: &Runtime<Studio>) -> String {
        let elements = rt.elements();
        ["welcome-notice-first", "welcome-notice-second"]
            .iter()
            .filter_map(|key| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(*key))?
                    .text
                    .as_deref()
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[cfg(feature = "workspace-experimental")]
    fn wait_for_review(rt: &mut Runtime<Studio>, key: &str) -> anyhow::Result<()> {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            rt.frame(0.16);
            if rt.find(key).is_some() && rt.state.welcome.as_ref().is_none_or(|w| w.idle()) {
                return Ok(());
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "{key} never mounted: {}",
                rt.state.notice
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn recovery_review_rejects_same_time_swap_before_inspection() -> anyhow::Result<()> {
        isolated_scan(
            "recovery_review_rejects_same_time_swap_before_inspection",
            |root| {
                use std::fs;
                let song = Controller::create(&root.join("Live.rizz"))?;
                let checkpoint = genuine_checkpoint(&song, 163.)?;
                let original = fs::read(&song)?;
                let edits = fs::read(&checkpoint)?;
                let backdrop = Controller::create(&root.join("Backdrop.rizz"))?;
                let mut studio = Studio::new(Score::load(&backdrop, true)?);
                studio.layout.recents.record(&song);
                studio.welcome = Some(super::State::default());
                let mut rt = Runtime::new(studio, view, (640., 400.), Env::new(true, 1.));
                rt.poll = Some(crate::poll);
                wait_for_review(&mut rt, "welcome-review-0")?;
                // Preserve the genuine take. Substitute the owner's saved bytes
                // (same project ID) and replay the observed modification time.
                let modified = fs::metadata(&checkpoint)?.modified()?;
                let retained = root.join("retained.rizz");
                fs::rename(&checkpoint, &retained)?;
                fs::copy(&song, &checkpoint)?;
                fs::OpenOptions::new()
                    .write(true)
                    .open(&checkpoint)?
                    .set_modified(modified)?;
                rt.click("welcome-review-0");
                wait_for_review(&mut rt, "review-status")?;
                assert!(rt.find("review-checkpoint").is_none());
                assert!(rt.elements().iter().any(|e| {
                    e.key.as_deref() == Some("review-status")
                        && e.text
                            .as_deref()
                            .is_some_and(|text| text.contains("checkpoint changed"))
                }));
                assert_eq!(rt.state.song.ctl.source(), backdrop);
                assert_eq!(fs::read(&song)?, original);
                assert_eq!(fs::read(checkpoint)?, original);
                assert_eq!(fs::read(retained)?, edits);
                Ok(())
            },
        )
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn recovery_review_offline_take_repairs_only_a_copy() -> anyhow::Result<()> {
        isolated_scan("recovery_review_offline_take_repairs_only_a_copy", |root| {
            use std::fs;
            let audio = root.join("Verse.wav");
            let moved = root.join("Moved.wav");
            fs::write(
                &audio,
                include_bytes!("../../../../examples/afterglow/break.wav"),
            )?;
            let song = root.join("Live.rizz");
            let seed = Controller::create(&root.join("Seed.rizz"))?;
            let media = {
                let mut ctl = Controller::open(&seed, true)?;
                let track = ctl.project().tracks()[0].id();
                ctl.import_audio(&audio, track, 0)?;
                ctl.save_as(&song)?;
                ctl.project().tracks()[0].clips()[0].media()
            };
            let checkpoint = genuine_checkpoint(&song, 173.)?;
            let original = fs::read(&song)?;
            let edits = fs::read(&checkpoint)?;
            fs::rename(audio, &moved)?;
            let backdrop = Controller::create(&root.join("Backdrop.rizz"))?;
            let mut studio = Studio::new(Score::load(&backdrop, true)?);
            studio.layout.recents.record(&song);
            studio.welcome = Some(super::State::default());
            let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
            rt.poll = Some(crate::poll);
            wait_for_review(&mut rt, "welcome-review-0")?;
            rt.click("welcome-review-0");
            wait_for_review(&mut rt, "review-checkpoint")?;
            let elements = rt.elements();
            assert!(elements.iter().any(|e| {
                e.key.as_deref().is_some_and(|key| {
                    key.starts_with("wui-rec-") && key.ends_with(&format!("-row-{media}-path"))
                }) && e
                    .text
                    .as_deref()
                    .is_some_and(|text| text.contains("Verse.wav"))
            }));
            assert!(elements.iter().any(|e| {
                e.key.as_deref() == Some("review-links")
                    && e.text
                        .as_deref()
                        .is_some_and(|text| text.contains("1 unavailable"))
            }));
            assert_eq!(rt.state.song.ctl.source(), backdrop);
            rt.click("review-checkpoint");
            wait_for_review(&mut rt, "relink-locate")?;
            assert!(rt.state.welcome.is_none());
            assert_eq!(rt.state.song.ctl.source(), backdrop);
            rt.click("relink-locate");
            rt.resolve_file_dialog(Some(seed)).unwrap();
            rt.frame(0.016);
            assert!(rt.find("relink-publish").is_none(), "reject wrong audio");
            rt.click("relink-locate");
            rt.resolve_file_dialog(Some(moved)).unwrap();
            rt.frame(0.016);
            rt.click("relink-publish");
            rt.frame(0.016);
            assert_ne!(rt.state.song.ctl.source(), checkpoint);
            assert_ne!(rt.state.song.ctl.source(), song);
            assert_eq!(rt.state.song.doc().tempo().get(), 173.);
            assert!(rt.state.song.ctl.native_audio(media).is_some());
            assert_eq!(fs::read(song)?, original);
            assert_eq!(fs::read(checkpoint)?, edits);
            Ok(())
        })
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn recovery_review_compact_keyboard_rejects_superseded_take() -> anyhow::Result<()> {
        isolated_scan(
            "recovery_review_compact_keyboard_rejects_superseded_take",
            |root| {
                use std::fs;
                let song = Controller::create(&root.join("Live.rizz"))?;
                let first = genuine_checkpoint(&song, 163.)?;
                let original = fs::read(&song)?;
                let edits = fs::read(&first)?;
                let backdrop = Controller::create(&root.join("Backdrop.rizz"))?;
                let mut studio = Studio::new(Score::load(&backdrop, true)?);
                studio.layout.recents.record(&song);
                studio.welcome = Some(super::State::default());
                let mut rt = Runtime::new(studio, view, (640., 400.), Env::new(true, 1.));
                rt.poll = Some(crate::poll);
                wait_for_review(&mut rt, "welcome-review-0")?;
                let press = |rt: &mut Runtime<Studio>, key| {
                    let ev = rune::KeyEvent {
                        key,
                        mods: rune::Mods::NONE,
                    };
                    rt.key(ev.clone());
                    rt.key_up(ev);
                    rt.frame(0.016);
                };
                press(&mut rt, rune::Key::Tab);
                assert_eq!(rt.presented_focus_key(), Some("welcome-review-0"));
                press(&mut rt, rune::Key::Enter);
                wait_for_review(&mut rt, "review-checkpoint")?;
                for key in ["review-back", "review-original", "review-checkpoint"] {
                    let (x, y) = rt.find(key).unwrap();
                    assert!(x > 0. && x < 640. && y > 0. && y < 400.);
                }
                assert!(rt.elements().iter().any(|e| {
                    e.key.as_deref() == Some("review-comparison")
                        && e.text
                            .as_deref()
                            .is_some_and(|text| text.contains("163.0 BPM"))
                }));
                let latest = genuine_checkpoint(&song, 179.)?;
                let latest_bytes = fs::read(&latest)?;
                for _ in 0..6 {
                    if rt.presented_focus_key() == Some("review-checkpoint") {
                        break;
                    }
                    press(&mut rt, rune::Key::Tab);
                }
                assert_eq!(rt.presented_focus_key(), Some("review-checkpoint"));
                press(&mut rt, rune::Key::Text(" ".into()));
                wait_for_review(&mut rt, "review-status")?;
                assert!(rt.elements().iter().any(|e| {
                    e.key.as_deref() == Some("review-status")
                        && e.text
                            .as_deref()
                            .is_some_and(|text| text.contains("checkpoint changed"))
                }));
                assert_eq!(rt.state.song.ctl.source(), backdrop);
                rt.click("review-back");
                wait_for_review(&mut rt, "welcome-review-0")?;
                assert_eq!(fs::read(song)?, original);
                assert_eq!(fs::read(first)?, edits);
                assert_eq!(fs::read(latest)?, latest_bytes);
                Ok(())
            },
        )
    }

    #[test]
    fn recovery_finds_only_the_chosen_temporary_project() -> anyhow::Result<()> {
        isolated_scan("recovery_finds_only_the_chosen_temporary_project", |root| {
            use std::{
                fs,
                time::{Duration, Instant},
            };

            fn wait(rt: &mut Runtime<Studio>) -> anyhow::Result<()> {
                let deadline = Instant::now() + Duration::from_secs(10);
                loop {
                    rt.frame(0.16);
                    let welcome = rt
                        .state
                        .welcome
                        .as_ref()
                        .expect("lookup must not open a project");
                    if welcome.scan_started && welcome.idle() {
                        return Ok(());
                    }
                    anyhow::ensure!(Instant::now() < deadline, "lookup did not finish");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }

            let tmp = std::env::temp_dir();
            let song = Controller::create(&tmp.join("My song.rizz"))?;
            let original = fs::read(&song)?;
            let checkpoint = genuine_checkpoint(&song, 177.)?;
            let snapshot = fs::read(&checkpoint)?;
            let other = Controller::create(&tmp.join("Neighbor.rizz"))?;
            let _other_checkpoint = genuine_checkpoint(&other, 149.)?;
            let clean = Controller::create(&tmp.join("Clean.rizz"))?;
            let backdrop = Controller::create(&root.join("Backdrop.rizz"))?;
            let mut studio = Studio::new(Score::load(&backdrop, true)?);
            studio.layout.recents.record(&song);
            assert!(studio.layout.recents.entries.is_empty());
            studio.welcome = Some(super::State::default());
            let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
            rt.poll = Some(crate::poll);
            wait(&mut rt)?;
            assert!(rt.find("welcome-recovery").is_none());

            // Choosing a clean neighbor must not discover either checkpoint.
            rt.click("welcome-find-recovery");
            rt.click("recovery-browse");
            rt.resolve_file_dialog(Some(clean)).unwrap();
            wait(&mut rt)?;
            assert!(rt.find("welcome-recovery").is_none());
            assert!(presented_notice(&rt).contains("No newer verified checkpoint"));
            assert_eq!(rt.state.song.ctl.source(), backdrop);

            // A missing portal can report Cancel. The manual path still works.
            rt.click("welcome-find-recovery");
            rt.click("recovery-browse");
            rt.resolve_file_dialog(None).unwrap();
            rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), Some("project-path"));
            rt.paste(song.to_str().unwrap());
            rt.frame(0.016);
            rt.click("project-path-confirm");
            wait(&mut rt)?;
            let offers = rt.state.welcome.as_ref().unwrap().offers();
            assert_eq!(offers.len(), 1);
            assert_eq!(offers[0].source, song);
            assert_eq!(offers[0].checkpoint, checkpoint);
            assert_eq!(rt.presented_focus_key(), Some("welcome-recover-open"));
            assert_eq!(rt.state.song.ctl.source(), backdrop);
            assert!(rt.state.layout.recents.entries.is_empty());
            rt.click("welcome-recovery-dismiss");
            rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), Some("welcome-find-recovery"));

            // A new explicit request can re-offer a dismissed checkpoint. The
            // existing dirty decision belongs to Recover, never to discovery.
            rt.update(|s, _| s.run(|ctl| ctl.set_tempo(137.)));
            rt.click("welcome-find-recovery");
            rt.click("recovery-browse");
            rt.resolve_file_dialog(Some(song.clone())).unwrap();
            wait(&mut rt)?;
            assert!(rt.state.prompt.is_none());
            rt.click("welcome-recover-open");
            rt.click("cancel-discard");
            assert_eq!(rt.state.song.ctl.source(), backdrop);
            assert_eq!(rt.state.song.doc().tempo().get(), 137.);
            rt.click("welcome-recover-open");
            rt.click("discard");
            rt.frame(0.016);
            assert!(rt.state.welcome.is_none());
            assert_eq!(rt.state.song.ctl.source(), checkpoint);
            assert_eq!(rt.state.song.doc().tempo().get(), 177.);
            assert!(rt.state.target.is_none());
            assert!(rt.state.layout.recents.entries.is_empty());
            assert!(
                crate::layout::Layout::load(&rt.state.paths.local)
                    .recents
                    .entries
                    .is_empty()
            );
            assert_eq!(fs::read(&song)?, original);
            assert_eq!(fs::read(&checkpoint)?, snapshot);
            Ok(())
        })
    }

    recent_case!(
        recovery_card_appears_for_crashed_recent_project,
        crashed_recent
    );
    fn crashed_recent() -> anyhow::Result<()> {
        // QA journey E6: a project crashes with an autosave checkpoint beside
        // it; bare relaunch must surface the recovery card even though the
        // boot project (the demo) itself has no recovery candidate. The
        // checkpoint here is genuine writer output, not a fabricated name.
        let root = iso_root("recovery");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let crashed = root.join(format!(
            "RecoveryTest-{}-{}.rizz",
            rizz_core::ProjectId::new(),
            rizz_core::ProjectId::new()
        ));
        Controller::create(&crashed)?;
        let checkpoint = genuine_checkpoint(&crashed, 177.)?;
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&crashed);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        // The production poll hook: the scan completes asynchronously after
        // the first frames, exactly as on a real launch — the memo
        // invalidation must repaint it.
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(
            rt.find("welcome-recovery").is_some(),
            "the recovery card must render for a crashed recent project"
        );
        assert!(
            rt.find("welcome-recover-open").is_some(),
            "the single-offer recover action must be present"
        );
        let elements = rt.elements();
        let rect = |key: &str| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect
        };
        let title = rect("welcome-recovery-title");
        let action = rect("welcome-recover-open");
        // In the modal the action is below the title. Only the dismiss
        // button occupies the same row as the long project name.
        let dismiss = rect("welcome-recovery-dismiss");
        assert!(title[0] + title[2] < dismiss[0]);
        assert!(title[1] + title[3] < action[1]);
        assert!(dismiss[1] + dismiss[3] < action[1]);
        rt.click("welcome-recover-open");
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.ctl.source(),
            checkpoint.as_path(),
            "recover opens the genuine checkpoint: {}",
            rt.state.song.ctl.source().display()
        );
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            177.,
            "the restored session carries the autosaved edit, not the original"
        );
        assert!(
            rt.state.target.is_none(),
            "a recovered checkpoint is never promoted to an ordinary save target"
        );
        let checkpoint_bytes = std::fs::read(&checkpoint)?;
        rt.frame(0.216);
        assert_eq!(
            std::fs::read(&checkpoint)?,
            checkpoint_bytes,
            "the checkpoint artifact itself is never rewritten by recovery"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        recovery_selects_newest_project_first_in_either_recent_order,
        newest_project
    );
    fn newest_project() -> anyhow::Result<()> {
        // QA's competing-checkpoint control: two genuinely recoverable
        // projects — alphabetical and recents order must be irrelevant, and
        // the musician must be able to choose either row.
        let root = iso_root("competing");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        // Names chosen so alphabetical order opposes recency: AlphaStale is
        // the older edit, ZetaFresh the newer one.
        let alpha = root.join("AlphaStale91.rizz");
        let zeta = root.join("ZetaFresh177.rizz");
        Controller::create(&alpha)?;
        Controller::create(&zeta)?;
        let _alpha_cp = genuine_checkpoint(&alpha, 91.)?;
        let zeta_cp = genuine_checkpoint(&zeta, 177.)?;
        for order in [(&alpha, &zeta), (&zeta, &alpha)] {
            let mut studio = demo_studio();
            studio.welcome = Some(crate::welcome::State::default());
            studio.layout.recents.record(order.0);
            studio.layout.recents.record(order.1);
            let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
            rt.poll = Some(crate::poll);
            settle_recents(&mut rt);
            assert!(
                rt.find("welcome-recovery").is_some(),
                "chooser renders in either order"
            );
            assert!(
                rt.find("welcome-recover-row-0").is_some()
                    && rt.find("welcome-recover-row-1").is_some(),
                "both recoverable projects must be selectable"
            );
            // Zeta's edit is the newer generation: it rows first either way.
            rt.click("welcome-recover-open-0");
            rt.frame(0.2);
            assert_eq!(
                rt.state.song.doc().tempo().get(),
                177.,
                "newest project rows first regardless of recents order"
            );
            assert_eq!(
                rt.state.song.ctl.source(),
                zeta_cp.as_path(),
                "row 0 recovers Zeta's checkpoint"
            );
        }
        // The second row must recover Alpha, the older edit — the musician's
        // choice is honored, never silently overridden.
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&alpha);
        studio.layout.recents.record(&zeta);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        rt.click("welcome-recover-open-1");
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            91.,
            "choosing the second row recovers the older project"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        recovery_prefers_newest_generation_within_one_project,
        newest_generation
    );
    fn newest_generation() -> anyhow::Result<()> {
        // Multiple generations of one project: the scan must offer the newest
        // valid edit, never the first directory entry. Both checkpoints are
        // genuine writer output; directory enumeration order is arbitrary.
        let root = iso_root("generations");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let project = root.join("GenTest.rizz");
        Controller::create(&project)?;
        let older = genuine_checkpoint(&project, 150.)?;
        // A second, later edit produces a newer generation.
        let newer = genuine_checkpoint(&project, 177.)?;
        assert_ne!(older, newer, "each generation is its own file");
        assert!(
            embedded_time(&newer) > embedded_time(&older),
            "writer generations must increase"
        );
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&project);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_some());
        rt.click("welcome-recover-open");
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            177.,
            "the newest generation is offered, not the first directory entry"
        );
        assert_eq!(rt.state.song.ctl.source(), newer.as_path());
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        recovery_ignores_invalid_stale_and_reverted_checkpoints,
        invalid_checkpoints
    );
    fn invalid_checkpoints() -> anyhow::Result<()> {
        // The invalid matrix — each control exercises exactly one validation
        // path: torn bytes, wrong identity, future generation, a directory
        // wearing a checkpoint name, staleness and the reverted edit.
        let root = iso_root("invalid");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let project = root.join("Mix.rizz");
        Controller::create(&project)?;
        let genuine = genuine_checkpoint(&project, 150.)?;
        let time = embedded_time(&genuine);
        let name = genuine.file_name().unwrap().to_string_lossy().to_string();
        let owner_prefix = "Mix.rizz.rune_";
        let suffix = name.trim_start_matches(owner_prefix);
        let mut fields = suffix.trim_end_matches(".rizz").split('_');
        let id = fields.next().unwrap().to_string();
        let _t = fields.next().unwrap();
        let writer = fields.next().unwrap().to_string();
        let genuine_bytes = std::fs::read(&genuine)?;
        // Staleness control: rewrite the project with identical content so
        // its mtime passes the genuine checkpoint — the checkpoint is valid
        // in every other way, so only the mtime validation can exclude it.
        std::thread::sleep(std::time::Duration::from_millis(30));
        let bytes = std::fs::read(&project)?;
        std::fs::write(&project, &bytes)?;
        // Everything below is written after the rewrite, so none of these
        // controls is stale — each must fall to its own validation path.
        // Torn bytes under a plausible newer-generation name:
        std::fs::write(
            root.join(format!("{owner_prefix}{id}_{}_{writer}.rizz", time + 10)),
            b"torn",
        )?;
        // Valid bytes but the wrong project id:
        std::fs::write(
            root.join(format!(
                "{owner_prefix}00000000-0000-0000-0000-000000000000_{}_{writer}.rizz",
                time + 11
            )),
            &genuine_bytes,
        )?;
        // Valid bytes but a generation impossibly far in the future:
        std::fs::write(
            root.join(format!(
                "{owner_prefix}{id}_{}_{writer}.rizz",
                u128::MAX / 2
            )),
            &genuine_bytes,
        )?;
        // A directory wearing a checkpoint name:
        std::fs::create_dir(root.join(format!("{owner_prefix}{id}_{}_{writer}.rizz", time + 12)))?;
        // Reverted edit: the project's own bytes as the newest generation.
        // Valid in every way — but identical to the saved document, so there
        // is nothing to recover.
        std::fs::write(
            root.join(format!("{owner_prefix}{id}_{}_{writer}.rizz", time + 13)),
            &bytes,
        )?;
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&project);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(
            rt.find("welcome-recovery").is_none(),
            "invalid, stale and reverted checkpoints must produce no offer"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        recovery_chooser_rows_are_keyboard_reachable_in_scan_order,
        chooser_order
    );
    fn chooser_order() -> anyhow::Result<()> {
        // Keyboard traversal: the recover actions and the dismissal must be
        // reachable by Tab alone, in the scan's presentation order, and a
        // focused row must activate with Enter — recovery is never mouse-only.
        let root = iso_root("keyboard");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let alpha = root.join("AlphaKeys.rizz");
        let zeta = root.join("ZetaKeys.rizz");
        Controller::create(&alpha)?;
        Controller::create(&zeta)?;
        let _ = genuine_checkpoint(&alpha, 91.)?;
        let _ = genuine_checkpoint(&zeta, 177.)?;
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&alpha);
        studio.layout.recents.record(&zeta);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_some());
        let tab = |rt: &mut Runtime<Studio>| {
            let event = rune::KeyEvent {
                key: rune::Key::Tab,
                mods: rune::Mods::default(),
            };
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };
        // Walk the whole focus ring, collecting where recovery controls sit.
        let mut order = Vec::new();
        for _ in 0..40 {
            tab(&mut rt);
            if let Some(key) = rt.presented_focus_key().map(str::to_string)
                && key.starts_with("welcome-recover")
                && !order.contains(&key)
            {
                order.push(key);
            }
        }
        let pos = |needle: &str| order.iter().position(|k| k == needle);
        assert!(
            pos("welcome-recover-open-0").is_some()
                && pos("welcome-recover-open-1").is_some()
                && pos("welcome-recovery-dismiss").is_some(),
            "every recovery control is keyboard-reachable: {order:?}"
        );
        // Scan order within the modal is cyclic: autofocus lands on the
        // first row's Recover, so the collection begins mid-ring. The row
        // invariant that matters — row N+1 immediately follows row N in
        // traversal order, wrapping the ring — holds cyclically.
        let n = order.len();
        assert!(
            n >= 3
                && (pos("welcome-recover-open-0").unwrap() + 1) % n
                    == pos("welcome-recover-open-1").unwrap(),
            "rows focus in scan order around the modal ring: {order:?}"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        recovery_within_project_follows_generation_not_mtime,
        generation_order
    );
    fn generation_order() -> anyhow::Result<()> {
        // QA control 3: within one project, writer generation order decides —
        // even when file mtimes say otherwise. The older edit is stamped with
        // the NEWER mtime: selection must still restore the newer generation.
        let root = iso_root("gen-vs-mtime");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let project = root.join("GenMtime.rizz");
        Controller::create(&project)?;
        let older = genuine_checkpoint(&project, 150.)?;
        let newer = genuine_checkpoint(&project, 177.)?;
        assert!(embedded_time(&newer) > embedded_time(&older));
        // Invert the mtimes with forward stamps: the stale generation looks
        // newer to the filesystem while both stay newer than their owner.
        let now = std::time::SystemTime::now();
        let hour = std::time::Duration::from_secs(3600);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&newer)?
            .set_modified(now + hour)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&older)?
            .set_modified(now + hour * 2)?;
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&project);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_some());
        rt.click("welcome-recover-open");
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            177.,
            "writer generation decides within a project, never file mtime"
        );
        assert_eq!(rt.state.song.ctl.source(), newer.as_path());
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn recovery_scan_gone_stale_fails_cleanly_without_touching_originals() -> anyhow::Result<()> {
        isolated_scan(
            "recovery_scan_gone_stale_fails_cleanly_without_touching_originals",
            stale_offer_in,
        )
    }

    fn stale_offer_in(root: &std::path::Path) -> anyhow::Result<()> {
        use std::time::{Duration, Instant};
        // QA control 7: the scan is a startup snapshot. If the checkpoint
        // vanishes before the musician clicks, the guarded open must fail
        // with a notice — no panic, no half-opened session, originals intact.
        let project = Controller::create(&root.join("Vanished.rizz"))?;
        let original_bytes = std::fs::read(&project)?;
        let checkpoint = genuine_checkpoint(&project, 177.)?;
        let backdrop = Controller::create(&root.join("Backdrop.rizz"))?;
        let mut studio = Studio::new(Score::load(&backdrop, true)?);
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&project);
        assert!(
            studio
                .layout
                .recents
                .entries
                .iter()
                .any(|e| e.path == project)
        );
        let boot_source = studio.song.ctl.source().to_path_buf();
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            rt.frame(0.16);
            let welcome = rt.state.welcome.as_ref().unwrap();
            if welcome.scan_started && welcome.idle() {
                break;
            }
            anyhow::ensure!(Instant::now() < deadline, "discovery did not settle");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(rt.find("welcome-recover-open").is_some());
        // The crash victim pulls the plug on the checkpoint itself.
        std::fs::remove_file(&checkpoint)?;
        rt.click("welcome-recover-open");
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.ctl.source(),
            boot_source.as_path(),
            "a vanished checkpoint never replaces the live session"
        );
        assert!(
            rt.state.notice.contains("Open:"),
            "the failure surfaces as a notice: {}",
            rt.state.notice
        );
        assert_eq!(
            std::fs::read(&project)?,
            original_bytes,
            "the original project is byte-identical throughout"
        );
        Ok(())
    }

    recent_case!(
        recovered_session_saves_as_sibling_and_survives_rapid_close,
        save_sibling
    );
    fn save_sibling() -> anyhow::Result<()> {
        // QA control 6: recover, then explicit guarded Save As beside the
        // original — the save succeeds, recents persist through an immediate
        // close, and a reopen carries the recovered content.
        let root = iso_root("save-continuity");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let project = root.join("Continuity.rizz");
        Controller::create(&project)?;
        let original_bytes = std::fs::read(&project)?;
        let _checkpoint = genuine_checkpoint(&project, 177.)?;
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&project);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        rt.click("welcome-recover-open");
        rt.frame(0.2);
        assert_eq!(rt.state.song.doc().tempo().get(), 177.);
        assert!(
            rt.state.target.is_none(),
            "recovery never adopts the checkpoint"
        );
        // The session reset rebuilds paths; redirect layout writes to scratch
        // only afterwards so nothing here can touch the real profile.
        rt.state.paths.local = root.join("config");
        // Explicit Save As to a sibling — the musician's explicit choice,
        // driven through the production file-menu flow.
        let saved = root.join("Continuity Recovered.rizz");
        rt.click("menu-file");
        rt.click("save-as");
        rt.resolve_file_dialog(Some(saved.clone())).unwrap();
        rt.frame(0.2);
        assert!(saved.exists(), "guarded save-as wrote the sibling");
        assert_eq!(
            std::fs::read(&project)?,
            original_bytes,
            "the original project is never overwritten as a side effect"
        );
        // Rapid close straight after the save: the teardown flush must carry
        // the recents entry to disk.
        rt.update(|s, tx| {
            let _ = crate::session::close_request(s, tx);
        });
        let on_disk = std::fs::read_to_string(root.join("config").join("layout.json"))?;
        assert!(
            on_disk.contains("Continuity Recovered.rizz"),
            "the saved sibling persists in recents through rapid close: {on_disk}"
        );
        // Reopening the saved sibling carries the recovered content.
        let reopen = crate::Score::load(&saved, true)?;
        assert_eq!(
            reopen.doc().tempo().get(),
            177.,
            "the saved project reopens with the recovered edit"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        welcome_columns_scroll_to_reveal_overflowed_controls,
        scroll_columns
    );
    fn scroll_columns() -> anyhow::Result<()> {
        // The scroll region is functional, not decorative: in a cramped
        // window the Open-project control starts clipped below the visible
        // region and the wheel must bring it up. Measured in a no-offer
        // session by design — while the recovery modal is open, background
        // wheel input is deliberately inert (covered in the isolation test),
        // so columns scrolling is a no-modal behavior.
        let root = iso_root("scrolling");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let project = root.join("ScrollTest.rizz");
        Controller::create(&project)?;
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&project);
        let mut rt = Runtime::new(studio, view, (1280., 560.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_none());
        let (_, before) = rt.find("welcome-open").expect("open control exists");
        for step in 0..30 {
            rt.wheel_event(rune::WheelEvent::new(0., -1.).at(640., 200.));
            rt.frame(0.016 + step as f64 * 0.016);
        }
        let (_, after) = rt.find("welcome-open").expect("open control exists");
        assert!(
            after < before - 20.,
            "scrolling raises overflowed controls into view: before={before} after={after}"
        );
        // And the region itself stays put — only its content moved.
        let region_before = rt.find("welcome-columns").expect("region exists");
        for step in 0..2 {
            rt.wheel_event(rune::WheelEvent::new(0., 1.).at(640., 200.));
            rt.frame(0.2 + step as f64 * 0.016);
        }
        let region_after = rt.find("welcome-columns").expect("region exists");
        assert_eq!(
            region_before, region_after,
            "the scroll region never drifts — content moves inside it"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn recovery_modal_fits_every_viewport_at_any_zoom() {
        // The structural invariant behind QA's modal direction: the recovery
        // surface answers only to the logical viewport, never to the notice
        // band or the bottom strip. Sweep count over QA's exact {0,1,2,4,8}
        // (comment-7853267005) with and without an active notice across the
        // zoom-divided compact heights — 1024x640 logical lays out at h=640
        // under 100% zoom, h=512 under 125% and h=426.7 under 150% — plus
        // 1280x800 logical at 100/125% (h=800/640) and the scale sweep u in
        // {1.0,1.25,1.5}.
        // Application zoom divides BOTH dimensions of the logical viewport —
        // the probe-verified truth behind the 682.67x426.67 hardest cell —
        // so the sweep pairs each zoom-divided width with its true height.
        for (w, h, u) in [
            (1024., 640., 1.0_f32),
            (819.2, 512., 1.0),
            (682.6667, 426.6667, 1.0),
            (1280., 800., 1.0),
            (1024., 640., 1.0),
            (1024., 640., 1.25),
            (1024., 640., 1.5),
        ] {
            for count in [0usize, 1, 2, 4, 8] {
                for notice in [false, true] {
                    let (modal_w, modal_h) = recovery_layout(count, notice, w, h, u);
                    if count == 0 {
                        assert_eq!(
                            modal_h, 0.,
                            "no offers means no surface: h={h} notice={notice}"
                        );
                        continue;
                    }
                    // The whole surface is always inside the viewport with
                    // its margin — the modal can never paint past the window
                    // edge, however small or zoomed.
                    assert!(
                        modal_h <= h - 32. * u + 0.01,
                        "modal taller than the viewport allows: h={h} u={u} count={count} notice={notice} modal_h={modal_h}"
                    );
                    assert!(
                        modal_w <= w - 48. * u + 0.01,
                        "modal wider than the viewport allows: w={w} h={h} u={u} count={count} notice={notice}"
                    );
                    // The operability floor from QA's rubric: at every matrix
                    // geometry the fixed chrome plus the first action must be
                    // fully present — never squeezed into a sliver. For one
                    // offer that means the entire fixed presentation; for
                    // several, the chrome plus at least one complete row.
                    let chrome =
                        (RECOVERY_CHROME_U + if notice { RECOVERY_NOTICE_U } else { 0. }) * u;
                    let minimum = if count == 1 {
                        chrome + RECOVERY_SINGLE_U * u
                    } else {
                        chrome + RECOVERY_ROW_PITCH_U * u
                    };
                    assert!(
                        modal_h >= minimum - 0.01,
                        "modal must always show its chrome and first action fully: h={h} u={u} count={count} notice={notice} modal_h={modal_h} minimum={minimum}"
                    );
                    // And at QA's actual matrix cells — where u sits at its
                    // 1.0 floor — nothing is clamped at all for the swept
                    // counts: the modal genuinely fits, so scrolling is a
                    // large-count/short-window affordance, never a crutch.
                    // The u>1 sweep cells may clamp (their content is half
                    // again taller); the chrome-plus-first-row floor above
                    // is the invariant there.
                    if h >= 426. && u == 1.0 {
                        let content = if count == 1 {
                            RECOVERY_SINGLE_U
                        } else {
                            count as f32 * RECOVERY_ROW_PITCH_U
                        };
                        let natural = chrome + content * u;
                        assert!(
                            (modal_h - natural).abs() < 0.01,
                            "matrix geometries must fit every row without clamping: h={h} u={u} count={count} notice={notice} modal_h={modal_h} natural={natural}"
                        );
                    }
                }
            }
        }
    }

    recent_case!(columns_never_move_for_recovery, fixed_columns);
    fn fixed_columns() -> anyhow::Result<()> {
        // The modal design contract, measured: ordinary Welcome content holds
        // fixed positions whether or not offers exist — there is no in-flow
        // recovery band and no shift cascade. Two runs at the same size, one
        // with a genuine offer and one without, must place the columns region
        // and the bottom strip at exactly the same positions.
        let root = iso_root("columns-fixed");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let project = root.join("Fixed.rizz");
        Controller::create(&project)?;
        let _ = genuine_checkpoint(&project, 150.)?;

        let measure = |with_offer: bool| -> f32 {
            let mut studio = demo_studio();
            studio.welcome = Some(crate::welcome::State::default());
            if with_offer {
                studio.layout.recents.record(&project);
            }
            let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
            rt.poll = Some(crate::poll);
            settle_recents(&mut rt);
            if with_offer {
                assert!(
                    rt.find("welcome-recovery").is_some(),
                    "modal present in the offer run"
                );
            } else {
                assert!(
                    rt.find("welcome-recovery").is_none(),
                    "no modal without offers"
                );
            }
            let (_, columns_y) = rt.find("welcome-columns").expect("columns exist");
            columns_y
        };
        let with = measure(true);
        let without = measure(false);
        assert_eq!(
            with, without,
            "the columns region never moves for recovery offers: with={with:?} without={without:?}"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    /// Shared setup for the modal behavioral suite: genuine projects with
    /// genuine checkpoint offers in one isolated root, scanned by the real
    /// worker.
    fn offers_runtime(
        root_name: &str,
        names: &[&str],
        viewport: (f32, f32),
    ) -> anyhow::Result<(std::path::PathBuf, Vec<std::path::PathBuf>, Runtime<Studio>)> {
        let root = iso_root(root_name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let mut projects = Vec::new();
        for name in names {
            let project = root.join(format!("{name}.rizz"));
            Controller::create(&project)?;
            let _ = genuine_checkpoint(&project, 150.)?;
            projects.push(project);
        }
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        for project in &projects {
            studio.layout.recents.record(project);
        }
        let mut rt = Runtime::new(studio, view, viewport, Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        Ok((root, projects, rt))
    }

    recent_case!(
        recovery_modal_explains_source_checkpoint_and_safe_choices,
        recovery_choices
    );
    fn recovery_choices() -> anyhow::Result<()> {
        let long = "Mélodie with a very long shared project name and alternate ending - Copy";
        for (id, names, size) in [
            ("solo", &["Song"][..], (640., 400.)),
            ("siblings", &["Song", long][..], (682.6667, 426.6667)),
            ("narrow", &["Song", long][..], (480., 400.)),
        ] {
            let (_, _, rt) = offers_runtime(id, names, size)?;
            let elements = rt.elements();
            let get = |key: &str| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key} at {size:?}"))
            };
            let body = get("welcome-recovery-body").rect;
            let inside = |rect: [f32; 4]| {
                assert!(
                    rect[0] >= body[0]
                        && rect[1] >= body[1]
                        && rect[0] + rect[2] <= body[0] + body[2] + 0.1
                        && rect[1] + rect[3] <= body[1] + body[3] + 0.1,
                    "outside body {body:?}: {rect:?} at {size:?}"
                );
            };
            let mut guide = Vec::new();
            for e in &elements {
                if e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("welcome-recovery-guide-"))
                {
                    inside(e.rect);
                    guide.push(e.text.as_deref().unwrap());
                }
            }
            let guide = guide.join(" ");
            for phrase in [
                "differ from",
                "Save As",
                "earlier file",
                "Recover opens the checkpoint",
                "source stays unchanged",
                "Dismiss keeps checkpoints",
                "Rune Backup",
                "previous saves",
            ] {
                assert!(guide.contains(phrase), "missing {phrase}: {guide}");
            }
            let dismiss = get("welcome-recovery-dismiss");
            assert!(dismiss.label.as_deref().unwrap().contains("session"));
            assert!(dismiss.help.as_deref().unwrap().contains("Find recovery"));
            let offers = rt.state.welcome.as_ref().unwrap().offers();
            assert_eq!(offers.len(), names.len());
            for (i, offer) in offers.iter().enumerate() {
                let source = get(&format!("welcome-recovery-source-{i}"));
                let checkpoint = get(&format!("welcome-recovery-checkpoint-{i}"));
                let open = if names.len() == 1 {
                    get("welcome-recover-open")
                } else {
                    get(&format!("welcome-recover-open-{i}"))
                };
                let file = source.text.as_deref().unwrap();
                assert!(file.starts_with("Source: "));
                if offer.source.ends_with("Song.rizz") {
                    assert!(file.ends_with("Song.rizz"));
                } else {
                    assert!(file.contains('…') && file.ends_with("Copy.rizz"), "{file}");
                }
                assert!(
                    checkpoint
                        .text
                        .as_deref()
                        .unwrap()
                        .starts_with("Checkpoint modified ")
                );
                let spoken = open.label.as_deref().unwrap();
                assert!(spoken.contains(&offer.source.display().to_string()));
                assert!(spoken.contains("modified"));
                let help = open.help.as_deref().unwrap();
                assert!(
                    help.contains("Save As") && help.contains("UTC") && !help.contains(".rune_")
                );
                assert!(
                    checkpoint
                        .help
                        .as_deref()
                        .unwrap()
                        .contains(&offer.checkpoint.display().to_string())
                );
                for line in [source, checkpoint] {
                    inside(line.rect);
                    for action in [
                        open,
                        #[cfg(feature = "workspace-experimental")]
                        get(&format!("welcome-review-{i}")),
                    ] {
                        inside(action.rect);
                        assert!(
                            line.rect[0] + line.rect[2] < action.rect[0]
                                || line.rect[1] + line.rect[3] < action.rect[1]
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn recovery_modal_future_checkpoint_is_not_just_now() {
        use std::time::{Duration, SystemTime};
        let now = SystemTime::now();
        assert_eq!(
            super::age_label(now + Duration::from_secs(3600)),
            "future date"
        );
        assert_eq!(
            super::age_label(now - Duration::from_secs(3 * 3600)),
            "3 hr ago"
        );
    }

    recent_case!(
        recovery_modal_operable_at_the_hardest_matrix_cell,
        compact_modal
    );
    fn compact_modal() -> anyhow::Result<()> {
        // QA's hardest cell first, behaviorally: 1024x640 logical under 150%
        // zoom lays out at h=426.7 — the geometry whose in-flow cap left
        // 18.2 units for the entire recovery surface. With the silent-audio
        // notice active (automatic under the hermetic test driver) and four
        // genuine offers, the modal must show its dismiss and every row's
        // Recover fully visible and clickable WITHOUT any scrolling, and a
        // click through the production flow must restore autosaved content.
        let (root, _projects, mut rt) = offers_runtime(
            "modal-hardest",
            &["Alpha", "Beta", "Gamma", "Delta"],
            (682.6667, 426.6667),
        )?;
        let (_mw, modal_h) = recovery_layout(4, true, 682.6667, 426.6667, 1.0);
        rt.find("welcome-recovery").expect("modal present");
        assert_build_label(&rt);
        assert!(
            !rt.state.notice.is_empty(),
            "the notice is active for the simultaneous worst case"
        );
        // The surface sits fully inside the viewport: centre placement puts
        // its top at (h - modal_h)/2, always positive with its margin.
        let modal_top = 426.6667_f32 / 2. - modal_h / 2.;
        assert!(
            modal_top >= 16. - 1.,
            "modal top keeps the viewport margin: top={modal_top}"
        );
        let modal_bottom = modal_top + modal_h;
        // Dismiss is fully visible and clickable without scrolling — fixed
        // in the header, never in the scroll body.
        let (_, dismiss_y) = rt.find("welcome-recovery-dismiss").expect("dismiss exists");
        assert!(
            dismiss_y > modal_top && dismiss_y < modal_top + 60.,
            "dismiss lives in the fixed header band: y={dismiss_y} top={modal_top}"
        );
        // Every row's Recover is fully visible without scrolling at this
        // geometry — the design fits all four rows with room to spare.
        let (_, row0_y) = rt.find("welcome-recover-row-0").expect("row 0 exists");
        let (_, row3_y) = rt.find("welcome-recover-row-3").expect("row 3 exists");
        assert!(
            row3_y + 14. < modal_bottom,
            "the last row is fully inside the surface without scrolling: row3_bottom={} modal_bottom={modal_bottom}",
            row3_y + 14.
        );
        assert!(row0_y > modal_top, "first row inside the surface");
        // Keyboard: the first Recover action holds initial focus.
        assert_eq!(
            rt.presented_focus_key().map(|k| k.to_string()),
            Some("welcome-recover-open-0".to_string()),
            "autofocus lands on the first Recover action"
        );
        // Click the last row's Recover through the production flow: tempo
        // 150 exists only in the checkpoint, never in the project on disk.
        rt.click("welcome-recover-open-3");
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            150.,
            "recovering the last row restores the newest autosave content"
        );
        assert!(
            rt.state.target.is_none(),
            "recovery never adopts the checkpoint"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        recovery_modal_single_offer_never_needs_scrolling,
        single_modal
    );
    fn single_modal() -> anyhow::Result<()> {
        // QA rubric row 2 at the hardest cell: the single-offer Recover is
        // fully visible and clickable without scrolling at every matrix
        // geometry — proven at the tightest one. Dismiss clickable too.
        let (root, _projects, mut rt) =
            offers_runtime("modal-single", &["Alpha"], (682.6667, 426.6667))?;
        rt.find("welcome-recovery").expect("modal present");
        rt.click("welcome-recover-open");
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            150.,
            "single-offer Recover restores autosaved content without any scrolling"
        );
        let _ = std::fs::remove_dir_all(root);
        // And the dismiss path at the same geometry, in a fresh session.
        let (root2, _p2, mut rt) =
            offers_runtime("modal-single-2", &["Alpha"], (682.6667, 426.6667))?;
        rt.click("welcome-recovery-dismiss");
        rt.frame(0.016);
        assert!(
            rt.find("welcome-recovery").is_none(),
            "dismiss clickable without scrolling at the hardest cell"
        );
        let _ = std::fs::remove_dir_all(root2);
        Ok(())
    }

    recent_case!(
        recovery_controls_activate_from_the_keyboard,
        keyboard_activation
    );
    fn keyboard_activation() -> anyhow::Result<()> {
        // Each case owns a full Studio runtime. Keep just one on the test
        // thread's stack at a time, even in unoptimized builds.
        keyboard_recover_second()?;
        keyboard_recover_first()?;
        keyboard_recover_single()?;
        keyboard_dismiss()
    }

    fn recovery_key(rt: &mut Runtime<Studio>, k: rune::Key) {
        // QA defect #3: focus traversal alone is insufficient — the focused
        // Recover and dismiss controls must activate on plain Enter and
        // Space. Covers keyboard selection of a NON-FIRST checkpoint and
        // keyboard session-only dismissal, per the rehearsal correction list.
        // Runtime::new has no AppSpec capture hook, so deliver keys through
        // Studio's actual capture function first — exactly as forge's editor
        // tests do — and only pass unclaimed keys to the focused tree. The
        // shipped binary consults the capture BEFORE any focused element, so
        // this is the only wiring whose Space routing matches the live app:
        // if the capture's guard ever drops the welcome surface again, Space
        // is consumed here and this test fails.
        let event = rune::KeyEvent {
            key: k,
            mods: rune::Mods::default(),
        };
        let mut captured = false;
        rt.update(|s, tx| captured = crate::studio_key_capture(s, &event.clone(), tx));
        if !captured {
            rt.key(event.clone());
        }
        rt.key_up(event);
        rt.frame(0.016);
    }

    #[inline(never)]
    fn keyboard_recover_second() -> anyhow::Result<()> {
        // Enter on a non-first row recovers exactly that project's autosave:
        // the fixture gives each project a distinct checkpoint tempo so the
        // recovered content itself proves which offer was chosen.
        let root = iso_root("modal-keyboard");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let mut projects = Vec::new();
        for (name, tempo) in [("Alpha", 150.), ("Beta", 160.), ("Gamma", 170.)] {
            let project = root.join(format!("{name}.rizz"));
            Controller::create(&project)?;
            let _ = genuine_checkpoint(&project, tempo)?;
            projects.push(project);
        }
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        for project in &projects {
            studio.layout.recents.record(project);
        }
        let mut rt = Runtime::new(studio, view, (682.6667, 426.6667), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        // Autofocus lands on row 0; Tab once to row 1's Recover.
        recovery_key(&mut rt, rune::Key::Tab);
        assert_eq!(
            rt.presented_focus_key(),
            Some("welcome-recover-open-1"),
            "tab reaches the second row's Recover"
        );
        recovery_key(&mut rt, rune::Key::Enter);
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            160.,
            "Enter on the second row recovers THAT project's autosave, not the first row's"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[inline(never)]
    fn keyboard_recover_first() -> anyhow::Result<()> {
        // Space activates as well, in a fresh session.
        let (root2, _p2, mut rt) = offers_runtime(
            "modal-keyboard-space",
            &["Alpha", "Beta"],
            (682.6667, 426.6667),
        )?;
        recovery_key(&mut rt, rune::Key::Text(" ".into()));
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            150.,
            "Space on the autofocused first row activates Recover"
        );
        let _ = std::fs::remove_dir_all(root2);
        Ok(())
    }

    #[inline(never)]
    fn keyboard_recover_single() -> anyhow::Result<()> {
        // Single-offer surfaces activate from the keyboard too — the single
        // presentation wires its own handler, distinct from the row buttons.
        let (root_single, _ps, mut rt) =
            offers_runtime("modal-keyboard-single", &["Solo"], (682.6667, 426.6667))?;
        assert_eq!(
            rt.presented_focus_key(),
            Some("welcome-recover-open"),
            "the single-offer Recover is autofocused"
        );
        recovery_key(&mut rt, rune::Key::Text(" ".into()));
        rt.frame(0.2);
        assert_eq!(
            rt.state.song.doc().tempo().get(),
            150.,
            "Space activates the single-offer Recover"
        );
        let _ = std::fs::remove_dir_all(root_single);
        Ok(())
    }

    #[inline(never)]
    fn keyboard_dismiss() -> anyhow::Result<()> {
        // Keyboard dismissal: focus the dismiss control and press Enter —
        // session-only, checkpoints preserved.
        let (root3, _p3, mut rt) = offers_runtime(
            "modal-keyboard-dismiss",
            &["Alpha", "Beta"],
            (682.6667, 426.6667),
        )?;
        let mut checkpoint_bytes: Vec<Vec<u8>> = std::fs::read_dir(&root3)
            .unwrap()
            .filter_map(|e| {
                let p = e.unwrap().path();
                p.file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| n.contains(".rune_"))
                    .and_then(|_| std::fs::read(&p).ok())
            })
            .collect();
        checkpoint_bytes.sort();
        assert!(!checkpoint_bytes.is_empty(), "fixture checkpoint exists");
        // Walk the ring until the dismiss control holds focus.
        for _ in 0..10 {
            recovery_key(&mut rt, rune::Key::Tab);
            if rt.presented_focus_key() == Some("welcome-recovery-dismiss") {
                break;
            }
        }
        assert_eq!(
            rt.presented_focus_key(),
            Some("welcome-recovery-dismiss"),
            "the dismiss control is keyboard-reachable"
        );
        recovery_key(&mut rt, rune::Key::Enter);
        rt.frame(0.2);
        assert!(
            rt.find("welcome-recovery").is_none(),
            "Enter on the dismiss control dismisses the modal"
        );
        let mut still_there: Vec<Vec<u8>> = std::fs::read_dir(&root3)
            .unwrap()
            .filter_map(|e| {
                let p = e.unwrap().path();
                p.file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| n.contains(".rune_"))
                    .and_then(|_| std::fs::read(&p).ok())
            })
            .collect();
        still_there.sort();
        assert_eq!(
            checkpoint_bytes, still_there,
            "keyboard dismissal is session-only: checkpoints byte-identical"
        );
        let _ = std::fs::remove_dir_all(root3);
        Ok(())
    }

    recent_case!(
        recovery_modal_long_project_title_never_crowds_the_dismiss,
        long_title
    );
    fn long_title() -> anyhow::Result<()> {
        // P2 rubric row: a verbose project name must not push the dismiss
        // control out of the header. The title is hard-bounded short of the
        // dismiss slot; without that bound its centre would drift right with
        // the natural text width and this test fails.
        let long = "My Very Long Project Title That Tests The Recovery Modal Layout";
        for size in [(682.6667f32, 426.6667f32), (1280., 720.), (2560., 1440.)] {
            let (root, _projects, mut rt) = offers_runtime("modal-longtitle", &[long], size)?;
            let elements = rt.elements();
            let rect = |key: &str| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap()
                    .rect
            };
            let title = rect("welcome-recovery-title");
            let title_right = title[0] + title[2];
            let dismiss_left = rect("welcome-recovery-dismiss")[0];
            assert!(
                title_right <= dismiss_left + 0.01,
                "title never reaches the dismiss slot at {size:?}: right={title_right} dismiss_left={dismiss_left}"
            );
            // And the dismiss remains clickable through the production path.
            rt.click("welcome-recovery-dismiss");
            rt.frame(0.016);
            assert!(
                rt.find("welcome-recovery").is_none(),
                "dismiss clickable with a long project title at {size:?}"
            );
            let _ = std::fs::remove_dir_all(root);
        }
        Ok(())
    }

    recent_case!(
        recovery_modal_scrolls_rows_into_reach_when_clamped,
        scroll_modal
    );
    fn scroll_modal() -> anyhow::Result<()> {
        // Reachability when the viewport genuinely cannot show every row:
        // a very short logical height clamps the modal so the rows area
        // scrolls. The clipped rows must rise into view under the wheel and
        // their Recover actions must become clickable — while the header,
        // dismiss and surface itself never move.
        let (root, _projects, mut rt) = offers_runtime(
            "modal-scroll",
            &["Alpha", "Beta", "Gamma", "Delta"],
            (1024., 200.),
        )?;
        let (_, modal_h) = recovery_layout(4, true, 1024., 200., 1.0);
        assert!(
            modal_h <= 200. - 32. + 0.01,
            "the modal respects the viewport bound even when clamped: {modal_h}"
        );
        rt.find("welcome-recovery").expect("modal present");
        let (_, dismiss_before) = rt.find("welcome-recovery-dismiss").expect("dismiss exists");
        let (_, row3_before) = rt
            .find("welcome-recover-row-3")
            .expect("row 3 exists in layout");
        let body = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("welcome-recovery-body"))
            .unwrap()
            .rect;
        let bottom = body[1] + body[3];
        assert!(row3_before > bottom, "the final row must start clipped");
        // With the guide and notice, 212 units of content share a 116-unit
        // viewport. Thirty one-unit deltas only scroll partway down. Wheel
        // over the mounted body and present the settled scroll before picking.
        let (x, y) = rt.find("welcome-recovery-body").unwrap();
        for _ in 0..4 {
            rt.wheel_event(rune::WheelEvent::new(0., -40.).at(x, y));
            rt.frame(0.016);
        }
        rt.settle_all();
        rt.frame(0.016);
        let (_, row3_after) = rt.find("welcome-recover-row-3").expect("row stays mounted");
        assert!(
            row3_after + 14. <= bottom,
            "the final row must scroll fully into view: before={row3_before} after={row3_after} body={body:?}"
        );
        assert!(
            row3_after < row3_before - 20.,
            "wheel scrolling raises clamped rows inside the fixed surface: before={row3_before} after={row3_after}"
        );
        let (_, dismiss_after) = rt.find("welcome-recovery-dismiss").expect("dismiss exists");
        assert_eq!(
            dismiss_before, dismiss_after,
            "the fixed header never scrolls with the body"
        );
        // And the once-clipped row's Recover now clicks through the
        // production recovery flow.
        for key in ["welcome-recover-row-3", "welcome-recover-open-3"] {
            let rect = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect;
            assert!(
                rect[1] >= body[1] && rect[1] + rect[3] <= bottom,
                "{key} clipped after wheel: rect={rect:?} body={body:?}"
            );
        }
        rt.click("welcome-recover-open-3");
        rt.frame(0.2);
        assert_eq!(rt.state.song.doc().tempo().get(), 150.);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        recovery_modal_isolates_input_and_preserves_checkpoints,
        modal_input
    );
    fn modal_input() -> anyhow::Result<()> {
        // Modality is deliberate, not decorative: while the surface is open
        // no pointer input reaches the obscured Welcome controls, clicking
        // outside does NOT dismiss it (the surface is the only place to act
        // on unsaved work), Escape dismisses as a deliberate keyboard act,
        // and dismissal never touches a single checkpoint byte on disk.
        let (root, projects, mut rt) =
            offers_runtime("modal-input", &["Alpha", "Beta"], (1280., 800.))?;
        rt.find("welcome-recovery").expect("modal present");
        let checkpoints: Vec<std::path::PathBuf> = projects
            .iter()
            .flat_map(|p| {
                std::fs::read_dir(p.parent().unwrap())
                    .unwrap()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|q| q.file_name().unwrap().to_string_lossy().contains(".rune_"))
                    .collect::<Vec<_>>()
            })
            .collect();
        let checkpoint_bytes: Vec<Vec<u8>> = checkpoints
            .iter()
            .map(|q| std::fs::read(q).unwrap())
            .collect();
        assert!(
            !checkpoint_bytes.is_empty(),
            "checkpoints exist before interaction"
        );
        // Background controls are inert: clicking the template area under
        // the modal must not start a project flow, and the surface stays.
        rt.pointer_move(120., 400.);
        rt.pointer_down(120., 400.);
        rt.pointer_up(120., 400.);
        rt.frame(0.016);
        assert!(
            rt.find("welcome-recovery").is_some(),
            "clicking outside does not dismiss the recovery surface"
        );
        // Escape is the deliberate keyboard dismissal.
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        rt.frame(0.2);
        assert!(
            rt.find("welcome-recovery").is_none(),
            "Escape dismisses the surface deliberately"
        );
        // Every checkpoint byte survives dismissal exactly.
        for (q, bytes) in checkpoints.iter().zip(&checkpoint_bytes) {
            assert_eq!(
                &std::fs::read(q)?,
                bytes,
                "dismissal never touches checkpoint bytes"
            );
        }
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn notice_band_keeps_its_slot_and_the_modal_restates_it() {
        // The notice contract after the modal redesign: the band itself is
        // ordinary in-flow content and never moves — 95.5u..126.5u at every
        // scale — while the recovery surface no longer anchors in flow at
        // all, so the historical overlap class is structurally impossible.
        // What the modal owes instead: an active notice is restated inside
        // the surface (verified behaviorally in the hardest-cell test), so
        // the warning stays accessible while the modal covers the band.
        for u in [0.55, 0.8, 1.0, 1.25, 1.5] {
            assert!(
                (notice_band_top(u) - 95.5 * u).abs() < 0.01,
                "the notice band never moves: u={u}"
            );
        }
    }

    #[test]
    fn columns_region_never_bleeds_into_the_strip() {
        // QA's compact-viewport defect: a minimum-height floor once pushed
        // the columns region past the strip boundary at 1024x640 / 125%
        // zoom, painting CREATE/RECENT over EXPLORE DEMOS/LEARN. The region
        // bottom is now strictly bounded — shrinking to nothing rather than
        // overlapping — at every height, shift and scale.
        for u in [1.0, 1.25, 1.5] {
            for h in [512., 640., 800., 1080.] {
                for shift in [0., 40., 120., 200.] {
                    let top = 128. * u + shift;
                    let bottom = columns_region_bottom(h, top, u);
                    let strip_bound = h - 250. * u - 18. * u - 8. * u;
                    assert!(
                        bottom <= strip_bound + 0.01 || bottom <= top + 0.01,
                        "region bottom must clear the strip or be empty: h={h} u={u} shift={shift} bottom={bottom} bound={strip_bound}"
                    );
                    assert!(
                        bottom >= top - 0.01,
                        "region height is never negative: h={h} u={u} shift={shift}"
                    );
                }
            }
        }
    }

    recent_case!(
        template_flow_creates_configured_project,
        configured_template
    );
    fn configured_template() -> anyhow::Result<()> {
        let root = iso_root("template");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let target = root.join("My Tune.rizz");
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        // Electronic production is index 1 in the template list.
        let cards = rt.elements();
        let choice = cards
            .iter()
            .find(|e| e.key.as_deref() == Some("welcome-template-1"))
            .unwrap();
        let name = choice.label.as_deref().unwrap();
        assert!(name.contains("124 BPM") && name.contains("Empty audio tracks"));
        for (track, _) in crate::templates::TEMPLATES[1].tracks {
            assert!(name.contains(*track));
        }
        rt.click("welcome-template-1");
        rt.frame(0.016);
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        let doc = rt.state.song.doc().clone();
        assert!(
            rt.find("welcome-screen").is_none(),
            "opening a project must leave the welcome screen"
        );
        assert_eq!(doc.tracks().len(), 4, "electronic template track count");
        assert_eq!(doc.tracks()[0].name(), "Drums");
        assert!((doc.tempo().get() - 124.0).abs() < 0.01);
        // The template is saved in place — reopening shows the same content.
        let reopened = Controller::open_preserving(&target, true)?;
        assert_eq!(reopened.project().tracks().len(), 4);
        // And the new project entered recent-project memory.
        assert!(
            rt.state
                .layout
                .recents
                .entries
                .iter()
                .any(|e| e.path.ends_with("My Tune.rizz")),
            "template project must be recorded in recents"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(empty_template_is_one_obvious_action, empty_template);
    fn empty_template() -> anyhow::Result<()> {
        let root = iso_root("empty");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let target = root.join("Blank.rizz");
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("welcome-template-0");
        rt.frame(0.016);
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        assert_eq!(rt.state.song.doc().tracks().len(), 1);
        assert!((rt.state.song.doc().tempo().get() - 120.0).abs() < 0.01);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(pin_and_remove_update_recents, pin_and_remove);
    fn pin_and_remove() -> anyhow::Result<()> {
        let mut studio = demo_studio();
        let song_path = iso_root("pinned").join("Test Song.rizz");
        studio.layout.recents.record(&song_path);
        studio.welcome = Some(crate::welcome::State::default());
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("welcome-pin-0").is_some());
        rt.click("welcome-pin-0");
        rt.frame(0.016);
        assert!(rt.state.layout.recents.entries[0].pinned);
        rt.click("welcome-remove-0");
        rt.frame(0.016);
        assert!(rt.state.layout.recents.entries.is_empty());
        Ok(())
    }

    #[test]
    fn template_cards_state_exactly_what_each_template_creates() {
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        let elements = rt.elements();
        for (i, spec) in crate::templates::TEMPLATES.iter().enumerate() {
            let key = format!("welcome-template-{i}");
            let card = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key.as_str()))
                .unwrap_or_else(|| panic!("missing {key}"));
            assert_eq!(card.role, "button", "{key}");
            assert!(card.focusable, "{key} must be focusable");
            let label = card.label.as_deref().unwrap_or_default();
            assert!(
                label.starts_with(&format!("New project: {} · ", spec.name)),
                "{label}"
            );
            assert!(label.contains(&format!("{} BPM", spec.tempo)), "{label}");
            assert!(label.contains("Empty audio tracks"), "{label}");
            for &(track, _) in spec.tracks {
                assert!(
                    label.contains(track),
                    "{key} label missing {track}: {label}"
                );
            }
            assert!(
                spec.description.contains("audio track"),
                "{} description must not imply instruments or racks it never creates: {}",
                spec.id,
                spec.description
            );
            assert!(
                elements
                    .iter()
                    .any(|e| e.text.as_deref() == Some(spec.description)),
                "{} description must be visible on its card",
                spec.id
            );
        }
    }

    recent_case!(
        welcome_workflow_rows_join_keyboard_order,
        workflow_keyboard_order
    );
    fn workflow_keyboard_order() -> anyhow::Result<()> {
        let root = iso_root("workflow-order");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let project = root.join("Recent.rizz");
        Controller::create(&project)?;
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&project);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_none());
        let elements = rt.elements();
        let recent = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("welcome-recent-0"))
            .expect("recent open row");
        assert_eq!(recent.role, "button");
        assert!(recent.focusable, "recent open row must be focusable");
        // The real Tab ring reaches every template card and the recent open row.
        rt.update(|_, tx| tx.focus("welcome-find-recovery", true));
        rt.frame(0.016);
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..80 {
            press_key(&mut rt, rune::Key::Tab);
            if let Some(key) = rt.presented_focus_key() {
                let key = key.to_owned();
                if !seen.contains(&key) {
                    seen.push(key);
                }
            }
        }
        for (i, _) in crate::templates::TEMPLATES.iter().enumerate() {
            let key = format!("welcome-template-{i}");
            assert!(seen.contains(&key), "Tab never reached {key}: {seen:?}");
        }
        assert!(
            seen.iter().any(|key| key.as_str() == "welcome-recent-0"),
            "Tab never reached the recent open row: {seen:?}"
        );
        rt.update(|_, tx| tx.focus("welcome-recent-0", true));
        rt.frame(0.016);
        assert!(
            rt.elements().iter().any(|e| {
                e.key.as_deref() == Some("welcome-recent-0") && e.focused && e.focus_visible
            }),
            "recent row shows its keyboard focus"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        welcome_workflow_rows_activate_with_enter_and_space,
        workflow_activation
    );
    fn workflow_activation() -> anyhow::Result<()> {
        let root = iso_root("workflow-activation");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;

        // Template card: Enter opens the real New project name chooser; Space
        // completes creation through the ordinary session transition.
        let target = root.join("Keyboard Template.rizz");
        let mut studio = demo_studio();
        let original = studio.song.ctl.source().to_owned();
        studio.welcome = Some(crate::welcome::State::default());
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        rt.update(|_, tx| tx.focus("welcome-template-1", true));
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("welcome-template-1"));
        press_key(&mut rt, rune::Key::Enter);
        let (kind, _) = rt
            .file_dialog()
            .expect("Enter on a template card opens the save chooser");
        assert_eq!(kind, rune::FileDialogKind::Save);
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        assert!(rt.state.welcome.is_some(), "cancelling stays on Welcome");
        assert_eq!(rt.state.song.ctl.source(), original.as_path());
        assert!(!target.exists());
        rt.update(|_, tx| tx.focus("welcome-template-1", true));
        rt.frame(0.016);
        press_key(&mut rt, rune::Key::Text(" ".into()));
        let (kind, _) = rt
            .file_dialog()
            .expect("Space on a template card opens the save chooser");
        assert_eq!(kind, rune::FileDialogKind::Save);
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.state.welcome.is_none(), "{}", rt.state.notice);
        assert_eq!(rt.state.song.ctl.source(), target.as_path());
        assert_eq!(rt.state.song.doc().tracks().len(), 4);
        assert_eq!(rt.state.song.doc().tracks()[0].name(), "Drums");
        assert!((rt.state.song.doc().tempo().get() - 124.).abs() < 0.01);

        // Existing recent project: both activation keys open it in a fresh session.
        let recent = root.join("Recent.rizz");
        Controller::create(&recent)?;
        for key in [rune::Key::Enter, rune::Key::Text(" ".into())] {
            let mut studio = demo_studio();
            studio.welcome = Some(crate::welcome::State::default());
            studio.layout.recents.record(&recent);
            let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
            rt.poll = Some(crate::poll);
            settle_recents(&mut rt);
            assert!(rt.find("welcome-recovery").is_none());
            rt.update(|_, tx| tx.focus("welcome-recent-0", true));
            rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), Some("welcome-recent-0"));
            press_key(&mut rt, key);
            rt.frame(0.2);
            rt.frame(0.016);
            assert_eq!(
                rt.state.song.ctl.source(),
                recent.as_path(),
                "{}",
                rt.state.notice
            );
            assert!(rt.state.welcome.is_none());
        }

        // Missing recent row: Enter routes to the Locate chooser rather than
        // silently doing nothing.
        let missing = root.join("Missing.rizz");
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&missing);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_none());
        rt.update(|_, tx| tx.focus("welcome-recent-0", true));
        rt.frame(0.016);
        press_key(&mut rt, rune::Key::Enter);
        let (kind, options) = rt
            .file_dialog()
            .expect("missing recent row opens the Locate chooser");
        assert_eq!(kind, rune::FileDialogKind::Open);
        assert_eq!(options.title.as_str(), "Open project");
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        assert!(rt.state.welcome.is_some());
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        welcome_workflow_focus_restores_to_the_opening_row,
        workflow_focus_restore
    );
    fn workflow_focus_restore() -> anyhow::Result<()> {
        let root = iso_root("workflow-focus");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let existing = root.join("Existing.rizz");
        Controller::create(&existing)?;
        let missing = root.join("Missing.rizz");

        // Template card -> unavailable chooser -> manual path dialog -> Escape:
        // focus returns to the template card that opened it.
        let mut studio = demo_studio();
        let original = studio.song.ctl.source().to_owned();
        studio.welcome = Some(crate::welcome::State::default());
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        rt.update(crate::session::open);
        rt.frame(0.016);
        assert!(rt.file_dialog().is_some());
        rt.update(|_, tx| tx.focus("welcome-template-1", true));
        rt.frame(0.016);
        press_key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.state.project_path.active(), "{}", rt.state.notice);
        assert_eq!(rt.presented_focus_key(), Some("project-path"));
        press_key(&mut rt, rune::Key::Escape);
        assert!(!rt.state.project_path.active());
        assert_eq!(
            rt.presented_focus_key(),
            Some("welcome-template-1"),
            "Escape returns focus to the template card that opened the path dialog"
        );
        assert!(rt.state.welcome.is_some());
        assert_eq!(rt.state.song.ctl.source(), original.as_path());

        // Missing recent row -> unavailable Locate chooser -> manual path
        // dialog -> Escape returns focus to that recent row.
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&missing);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_none());
        rt.update(crate::session::open);
        rt.frame(0.016);
        rt.update(|_, tx| tx.focus("welcome-recent-0", true));
        rt.frame(0.016);
        press_key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.state.project_path.active(), "{}", rt.state.notice);
        assert_eq!(rt.presented_focus_key(), Some("project-path"));
        press_key(&mut rt, rune::Key::Escape);
        assert!(!rt.state.project_path.active());
        assert_eq!(
            rt.presented_focus_key(),
            Some("welcome-recent-0"),
            "Escape returns focus to the missing recent row"
        );

        // Dirty session: Enter on an existing recent row opens the confirm
        // dialog; Escape cancels it and returns focus to the row.
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&existing);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_none());
        rt.update(|s, _| s.run(|ctl| ctl.set_tempo(137.)));
        rt.frame(0.016);
        let session = rt.state.session_id;
        rt.update(|_, tx| tx.focus("welcome-recent-0", true));
        rt.frame(0.016);
        press_key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.state.prompt.is_some(),
            "dirty session asks before opening"
        );
        assert_eq!(rt.presented_focus_key(), Some("save-and-continue"));
        press_key(&mut rt, rune::Key::Escape);
        rt.frame(0.016);
        assert!(rt.state.prompt.is_none());
        assert_eq!(rt.state.session_id, session);
        assert_eq!(rt.state.song.doc().tempo().get(), 137.);
        assert_eq!(
            rt.presented_focus_key(),
            Some("welcome-recent-0"),
            "cancelling the dirty prompt returns focus to the recent row"
        );
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    recent_case!(
        welcome_workflow_pin_remove_and_clear_restore_focus,
        workflow_recent_focus
    );
    #[test]
    fn welcome_unpin_beyond_six_rendered_rows_focuses_mounted_fallback() -> anyhow::Result<()> {
        isolated_scan(
            "welcome_unpin_beyond_six_rendered_rows_focuses_mounted_fallback",
            |_| {
                let root = iso_root("workflow-unpin-offscreen");
                let _ = std::fs::remove_dir_all(&root);
                std::fs::create_dir_all(&root)?;
                let paths: Vec<_> = (0..7)
                    .map(|i| root.join(format!("Project {i}.rizz")))
                    .collect();
                for path in &paths {
                    Controller::create(path)?;
                }
                let mut studio = demo_studio();
                studio.welcome = Some(crate::welcome::State::default());
                for path in &paths {
                    studio.layout.recents.record(path);
                    studio.layout.recents.set_pinned(path, true);
                }
                // Seven pinned rows are recorded; only six render. The newest
                // entry is pinned row 0.
                let newest = studio.layout.recents.entries[0].path.clone();
                let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
                rt.poll = Some(crate::poll);
                settle_recents(&mut rt);
                assert!(rt.find("welcome-recovery").is_none());
                assert!(rt.find("welcome-pin-0").is_some());
                assert!(rt.find("welcome-pin-6").is_none());
                rt.update(|_, tx| tx.focus("welcome-pin-0", true));
                rt.frame(0.016);
                press_key(&mut rt, rune::Key::Enter);
                rt.frame(0.016);
                let index = rt
                    .state
                    .layout
                    .recents
                    .entries
                    .iter()
                    .position(|entry| entry.path.as_path() == newest.as_path())
                    .expect("unpinned entry remains listed");
                assert_eq!(index, 6, "unpin moves the pin past the rendered rows");
                assert!(!rt.state.layout.recents.entries[index].pinned);
                assert!(rt.find("welcome-pin-6").is_none());
                assert_eq!(
                    rt.presented_focus_key(),
                    Some("welcome-recent-0"),
                    "focus lands on a mounted row when the pin target is offscreen"
                );
                let _ = std::fs::remove_dir_all(&root);
                Ok(())
            },
        )
    }
    fn workflow_recent_focus() -> anyhow::Result<()> {
        let root = iso_root("workflow-recent-focus");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let first = root.join("First.rizz");
        let second = root.join("Second.rizz");
        Controller::create(&first)?;
        Controller::create(&second)?;
        let mut studio = demo_studio();
        studio.welcome = Some(crate::welcome::State::default());
        studio.layout.recents.record(&first);
        studio.layout.recents.record(&second);
        let mut rt = Runtime::new(studio, view, (1280., 800.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        settle_recents(&mut rt);
        assert!(rt.find("welcome-recovery").is_none());
        // Newest first: [Second, First]. Enter on First's pin (index 1) pins
        // it and resorts to [First, Second]; focus follows First's pin.
        assert_eq!(
            rt.state.layout.recents.entries[1].path.as_path(),
            first.as_path()
        );
        rt.update(|_, tx| tx.focus("welcome-pin-1", true));
        rt.frame(0.016);
        press_key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert!(rt.state.layout.recents.entries[0].pinned);
        assert_eq!(
            rt.state.layout.recents.entries[0].path.as_path(),
            first.as_path()
        );
        assert_eq!(
            rt.presented_focus_key(),
            Some("welcome-pin-0"),
            "focus follows the pinned project after the re-sort"
        );
        // Removing one row with Enter moves focus to the surviving row's open
        // control, never to the next project's remove button.
        rt.update(|_, tx| tx.focus("welcome-remove-0", true));
        rt.frame(0.016);
        press_key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert_eq!(rt.state.layout.recents.entries.len(), 1);
        assert_eq!(rt.presented_focus_key(), Some("welcome-recent-0"));
        // Clearing the last unpinned row unmounts Clear history; focus lands
        // on the stable Open project control.
        rt.update(|_, tx| tx.focus("welcome-clear-recents", true));
        rt.frame(0.016);
        press_key(&mut rt, rune::Key::Enter);
        rt.frame(0.016);
        assert!(rt.state.layout.recents.entries.is_empty());
        assert_eq!(rt.presented_focus_key(), Some("welcome-open"));
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn notice_wrap_keeps_reason_and_guidance_visible() {
        // Short notices stay on one line.
        let (line1, line2) = super::wrap_notice("Output unchanged", 80);
        assert_eq!(line1, "Output unchanged");
        assert!(line2.is_none());
        // Long notices split at a word boundary: the reason fills line one
        // and the retry guidance survives on line two rather than being
        // elided off the end of a single line.
        let long = concat!(
            "New project: cannot create the project home ",
            "C:\\Users\\user\\Documents\\RizzDAW Projects: ",
            "Cannot create a file when that file already exists. (os error 183) ",
            "- free the path or fix its permissions, then try again"
        );
        let (line1, line2) = super::wrap_notice(long, 90);
        assert!(line1.len() <= 90, "line one respects the budget");
        let line2 = line2.expect("long notice wraps to a second line");
        assert!(
            line2.contains("permissions")
                || line2.contains("try again")
                || line2.contains("free the path"),
            "retry guidance survives on line two: {line1:?} / {line2:?}"
        );
    }
}
