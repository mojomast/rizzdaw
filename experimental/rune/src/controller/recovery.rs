//! Rune-only checkpoints. The active project and every earlier generation are inputs,
//! never save targets. Open an offer through the normal guarded project transition.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use rizz_core::{Document, ProjectId};
use rizz_persist::AutosavePolicy;

use super::{Controller, project};

mod identity;
pub(super) use identity::verify as verify_checkpoint;

// Include the exact original filename: Save As and Save Copy preserve the UUID.
// Strip just our own strictly parsed suffix when checkpointing a recovered file.
fn checkpoint_parts(path: &Path) -> Option<(PathBuf, ProjectId, u128, ProjectId)> {
    if path.extension()? != "rizz" {
        return None;
    }
    let stem = Path::new(path.file_stem()?);
    let mut fields = stem.extension()?.to_str()?.split('_');
    if fields.next()? != "rune" {
        return None;
    }
    let id = fields.next()?.parse::<ProjectId>().ok()?;
    let time = fields.next()?.parse().ok()?;
    let tag = fields.next()?.parse::<ProjectId>().ok()?;
    if fields.next().is_some() {
        return None;
    }
    Some((path.with_file_name(stem.file_stem()?), id, time, tag))
}

// Also reserve case aliases on output. Keep discovery and digest verification
// on the original spelling, including the owner's exact filename.
pub(super) fn reserved_checkpoint(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| checkpoint_parts(Path::new(&name.to_ascii_lowercase())).is_some())
}

fn generation(path: &Path, id: ProjectId) -> Option<(PathBuf, u128)> {
    let (owner, actual, time, _) = checkpoint_parts(path)?;
    (actual == id).then_some((owner, time))
}

fn timestamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

// An earlier revision can finish publishing *after* an in-place Save. Its
// filesystem mtime alone would resurrect that take on the next launch. Check
// the time the immutable revision was captured, in both discovery paths.
fn captured_since_save(time: u128, modified: SystemTime) -> bool {
    time >= modified
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

fn tagged_path(source: &Path, id: ProjectId, time: u128, tag: ProjectId) -> PathBuf {
    let mut base = generation(source, id).map_or_else(|| source.to_owned(), |(base, _)| base);
    base.as_mut_os_string()
        .push(format!(".rune_{id}_{time}_{tag}.rizz"));
    base
}

#[cfg(test)]
fn destination(source: &Path, id: ProjectId, time: u128) -> PathBuf {
    // Legacy writers used a random v4 suffix.
    tagged_path(source, id, time, ProjectId::new())
}

fn discover(source: &Path, original: &Document, before: u128) -> Result<Option<PathBuf>> {
    let id = original.meta().id;
    let (base, opened) = generation(source, id).unwrap_or_else(|| (source.to_owned(), 0));
    let modified = fs::metadata(source)?.modified()?;
    let mut found = Vec::new();
    for entry in fs::read_dir(source.parent().context("missing project directory")?)? {
        let entry = entry?;
        let path = entry.path();
        if let Some((owner, time)) = generation(&path, id)
            && owner == base
            && time > opened
            && time <= before
            && captured_since_save(time, modified)
            && entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|m| m >= modified)
        {
            found.push((time, path));
        }
    }
    // Explicit open keeps its normal project-size rules. The smaller review
    // budget must not cause it to prefer an older edit over a valid large one.
    found.sort_unstable();
    for (_, path) in found.into_iter().rev() {
        if let Ok((loaded, digest)) = project::read_session(&path, true)
            && loaded.document.meta().id == id
            && verify_checkpoint(&path, id, digest.as_deref()).is_ok()
        {
            return Ok((loaded.document.as_ref() != original).then_some(path));
        }
    }
    Ok(None)
}

type Rejected = std::collections::BTreeMap<std::ffi::OsString, (u64, SystemTime, blake3::Hash)>;

// Match Review's admission limit. An oversized or changing file is never
// recorded as a verified rejection; it still vetoes review of older inputs.
fn review_bytes(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    const LIMIT: u64 = 16 << 20;
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let opened = file.metadata().ok()?;
    if !opened.is_file() || opened.len() != meta.len() {
        return None;
    }
    let mut bytes = vec![0; meta.len() as usize];
    file.read_exact(&mut bytes).ok()?;
    if file.metadata().ok()?.len() != meta.len() {
        return None;
    }
    if rizz_persist::container::has_magic(&bytes)
        && rizz_persist::container::read_header(&bytes)
            .is_ok_and(|header| header.uncompressed_len > LIMIT)
    {
        return None;
    }
    Some(bytes)
}

fn newest_edit(
    mut found: Vec<(u128, PathBuf)>,
    original: &Document,
) -> Option<(u128, PathBuf, Rejected)> {
    found.sort_unstable();
    let mut rejected = Rejected::new();
    let mut budget = 16_u64 << 20;
    let processors = rizz_engine::DspProcessorFactory::new();
    // Ignore torn, unsupported or misnamed containers, not all earlier generations.
    for (time, path) in found.into_iter().rev() {
        // Keep the exact bytes that failed discovery pinned by digest. A second
        // read after a decode error could accidentally bless a repaired file.
        let bytes = review_bytes(&path)?;
        let hash = blake3::hash(&bytes);
        let codec = project::Builtins;
        let forge = rizzdaw_cli::forge::ProjectForge::new(&path, &codec, &processors);
        // Same offline admission as project::read_generation, without warnings.
        if let Ok(loaded) = rizz_persist::project::decode_any(&bytes, &forge)
            && !loaded.read_only
            && loaded.document.meta().id == original.meta().id
            && super::forge::check_live_patches(&loaded.document).is_ok()
            && {
                let digest = (rizz_persist::container::has_magic(&bytes)
                    && loaded.source_schema_version == rizz_persist::SCHEMA_VERSION)
                    .then(|| hash.to_string());
                verify_checkpoint(&path, original.meta().id, digest.as_deref()).is_ok()
            }
        {
            return (loaded.document.as_ref() != original).then_some((time, path, rejected));
        }
        // Unrecorded siblings still block Review; never expand its I/O budget.
        let len = bytes.len() as u64;
        if rejected.len() < 16
            && len <= budget
            && let Ok(meta) = fs::symlink_metadata(&path)
            && meta.is_file()
            && meta.len() == len
            && let Ok(modified) = meta.modified()
        {
            budget -= len;
            rejected.insert(path.file_name()?.to_owned(), (len, modified, hash));
        }
    }
    None
}

/// A verified offer, not a save target. Display the original path so projects
/// with the same name in different folders remain distinguishable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentOffer {
    pub source: PathBuf,
    pub checkpoint: PathBuf,
    pub modified: SystemTime,
    rejected: Rejected,
}

impl RecentOffer {
    /// Only rejected generations actually examined before selecting this edit.
    pub fn rejected(&self) -> &Rejected {
        &self.rejected
    }
}

/// Default choice for consumers that cannot display the full list. Production
/// presents the whole disambiguated list, so this exists for the scan tests.
#[cfg(test)]
pub fn recent_candidate(sources: &[PathBuf]) -> Option<PathBuf> {
    recent_offers(sources)
        .into_iter()
        .next()
        .map(|x| x.checkpoint)
}

/// Call on a worker. One verified edit per recent project. Within a project
/// the writer's monotonic generation orders checkpoints (as for `discover`);
/// across projects use actual file mtime, generation and a stable path tie.
/// Open the selected checkpoint through the normal guarded transition.
pub fn recent_offers(sources: &[PathBuf]) -> Vec<RecentOffer> {
    use std::collections::{BTreeMap, BTreeSet};

    let before = timestamp();
    let mut projects = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    for source in sources {
        if let Some(dir) = source.parent()
            && let Ok(meta) = fs::symlink_metadata(source)
            && meta.is_file()
            && let Ok(modified) = meta.modified()
            && checkpoint_parts(source).is_none()
        {
            dirs.insert(dir);
            projects.insert(source, (modified, Vec::new()));
        }
    }
    // Enumerate each directory once. Do not decode projects with no plausible
    // checkpoint or use directory order as a proxy for generation time.
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some((owner, id, time, _)) = checkpoint_parts(&path)
                && time > 0
                && time <= before
                && let Some((modified, found)) = projects.get_mut(&owner)
                && captured_since_save(time, *modified)
                && entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|m| m >= *modified)
            {
                found.push((id, time, path));
            }
        }
    }
    let mut ranked: Vec<_> = projects
        .into_iter()
        .filter_map(|(source, (_, found))| {
            if found.is_empty() {
                return None;
            }
            let original = project::read_preserving(source).ok()?.document;
            let matching = found
                .into_iter()
                .filter_map(|(id, time, path)| (id == original.meta().id).then_some((time, path)))
                .collect();
            let (generation, checkpoint, rejected) = newest_edit(matching, &original)?;
            let meta = fs::symlink_metadata(&checkpoint).ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((
                generation,
                RecentOffer {
                    source: source.clone(),
                    checkpoint,
                    modified: meta.modified().ok()?,
                    rejected,
                },
            ))
        })
        .collect();
    ranked.sort_unstable_by(|(ta, a), (tb, b)| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| tb.cmp(ta))
            .then_with(|| a.source.cmp(&b.source))
    });
    ranked.into_iter().map(|(_, offer)| offer).collect()
}

type Scan = JoinHandle<Result<Option<PathBuf>>>;
type Checkpoint = (u64, Arc<Document>);
struct Written {
    checkpoint: Checkpoint,
    media: Result<()>,
}
type Write = JoinHandle<Result<Written>>;

// Studio's experimental checkpoint policy, independent of production autosave.
// One immutable write per source at a time; coalesce to the latest committed
// revision at the deadline. These bound *scheduling*, not disk/worker latency.
const COALESCE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(5);
const HARVEST: Duration = Duration::from_millis(150);

#[derive(Default)]
pub struct Recovery {
    source: PathBuf,
    #[cfg(any(unix, windows))]
    session: std::sync::Weak<()>,
    scan: Option<Scan>,
    candidate: Option<PathBuf>,
    failure: Option<String>,
    write: Option<Write>,
    saved: Option<Checkpoint>,
    due: Option<Instant>,
    last_start: Option<Instant>,
    was_dirty: bool,
    waiting_for_commit: bool,
    last_time: u128,
}

impl Recovery {
    // Undo can restore the same Arc after an in-place save has made the
    // earlier checkpoint too old for discovery. Only coalesce within a revision.
    fn checkpointed(&self, ctl: &Controller) -> bool {
        self.saved.as_ref().is_some_and(|(revision, doc)| {
            *revision == ctl.document_revision() && Arc::ptr_eq(doc, ctl.project())
        })
    }

    pub fn next_wake(&self) -> Option<Duration> {
        self.next_wake_at(Instant::now())
    }

    fn next_wake_at(&self, now: Instant) -> Option<Duration> {
        if self.write.is_some() {
            return Some(HARVEST);
        }
        let due = self
            .due
            .filter(|_| !self.waiting_for_commit)
            .map(|t| t.saturating_duration_since(now));
        if self.scan.is_some() {
            return Some(due.map_or(HARVEST, |delay| delay.min(HARVEST)));
        }
        due
    }
    fn bind(&mut self, ctl: &Controller) -> Result<()> {
        // A second Open can have the same path, project ID and revision. Only
        // the per-open token survives history staging without crossing opens.
        #[cfg(any(unix, windows))]
        let session = Arc::downgrade(&ctl.history.save_session);
        #[cfg(any(unix, windows))]
        let same_session = self.session.ptr_eq(&session);
        #[cfg(not(any(unix, windows)))]
        let same_session = true;
        if self.source != ctl.source() || !same_session {
            // A detached writer still owns the old source and snapshot. Its result
            // must never mark a new Save As destination as checkpointed.
            let source = ctl.source().to_owned();
            let doc = ctl.project().clone();
            let dirty = ctl.undo_stack().is_dirty();
            let cutoff = timestamp();
            *self = Self {
                source: source.clone(),
                #[cfg(any(unix, windows))]
                session,
                last_time: generation(&source, doc.meta().id)
                    .map_or(cutoff, |(_, t)| t.max(cutoff)),
                ..Self::default()
            };
            // Welcome has no original on disk. A missing digest alone cannot
            // distinguish this placeholder from an opened legacy project.
            if ctl.history.welcome_placeholder {
                return Ok(());
            }
            // The chosen path may have changed since the worker offered it.
            // Check the exact bytes loaded by Open, without any UI-thread I/O.
            verify_checkpoint(&source, doc.meta().id, ctl.history.opened_digest.as_deref())?;
            self.scan = Some(Builder::new().name("rune-discover".into()).spawn(move || {
                // A first poll can already contain edits. Compare old
                // offers against the disk baseline, not those edits.
                let original = if dirty {
                    project::read_preserving(&source)?.document
                } else {
                    doc
                };
                discover(&source, &original, cutoff)
            })?);
        }
        Ok(())
    }

    /// Poll from the UI timer, including during stopped transport. A returned
    /// notice means a new offer or a failure; the offer persists until dismissed.
    pub fn tick(&mut self, ctl: &Controller) -> Option<String> {
        match self.tick_result(ctl) {
            Ok(true) => Some("Rune recovery snapshot available".into()),
            Ok(false) => None,
            Err(e) => Some(format!("Recovery: {e:#}")),
        }
    }

    /// True when discovery added an offer. A client that renders `candidate`
    /// directly can repaint without treating the offer as an error or a new
    /// foreground action. Use this *instead* of `tick`, never in addition.
    pub fn tick_result(&mut self, ctl: &Controller) -> Result<bool> {
        self.poll(ctl, Instant::now()).inspect_err(|error| {
            self.failure = Some(format!("Recovery: {error:#}"));
        })
    }

    /// A quiet poll is not a successful retry. Keep the latest warning with
    /// this source/session, independent of foreground notices and offers.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    fn poll(&mut self, ctl: &Controller, now: Instant) -> Result<bool> {
        // Failure to start a discovery worker must not prevent protection.
        let binding = self.bind(ctl);
        let dirty = ctl.undo_stack().is_dirty();
        if self.was_dirty && !dirty {
            self.dismiss();
            self.failure = None;
            self.last_start = None;
            self.saved = None;
        }
        self.was_dirty = dirty;
        // Gesture completion and plugin commit already wake the UI poll.
        self.waiting_for_commit = ctl.plugin_changes_pending() || ctl.undo_stack().in_gesture();
        let mut media = Ok(());
        if let Some(worker) = self.write.take_if(|w| w.is_finished()) {
            match worker
                .join()
                .unwrap_or_else(|_| Err(anyhow!("snapshot worker failed")))
            {
                Ok(written) => {
                    // The edit is durable. Report an offline reference once,
                    // without writing duplicate files on every retry deadline.
                    self.saved = Some(written.checkpoint);
                    if dirty && self.checkpointed(ctl) {
                        self.failure = None;
                        media = written.media;
                    }
                }
                Err(error) if dirty => {
                    self.due = Some(now + RETRY);
                    return Err(error.context("checkpoint failed; use Save As to protect edits"));
                }
                // Save or Undo already made this write obsolete. Still harvest
                // discovery below: its errors matter even on a clean project.
                Err(_) => {}
            }
        }
        if !dirty || self.checkpointed(ctl) {
            self.due = None;
        } else if self.write.is_none() {
            // Never debounce from the latest move. A gesture spanning the
            // deadline defers until commit, without arming a zero-delay loop.
            let first = if cfg!(feature = "workspace-experimental") {
                self.last_start.map_or(now, |start| start + COALESCE)
            } else {
                now + AutosavePolicy::DEFAULT_INTERVAL
            };
            let deadline = *self.due.get_or_insert(first);
            if now >= deadline
                && !self.waiting_for_commit
                && let Err(error) = self.start(ctl, now)
            {
                self.due = Some(now + RETRY);
                return Err(error.context("cannot start checkpoint; use Save As to protect edits"));
            }
        }
        media?;
        binding?;
        if let Some(worker) = self.scan.take_if(|w| w.is_finished()) {
            self.candidate = worker
                .join()
                .map_err(|_| anyhow!("discovery worker failed"))??;
            return Ok(self.candidate.is_some());
        }
        Ok(false)
    }

    pub fn candidate(&self) -> Option<&Path> {
        self.candidate.as_deref()
    }

    /// Hide this session's offer only. Never unlink a path from discovery.
    pub fn dismiss(&mut self) {
        self.scan = None;
        self.candidate = None;
    }

    /// Request an immediate checkpoint. False means clean, unchanged or busy.
    /// Completion/error is polled by `tick`; even a successful write is not Save As.
    pub fn snapshot(&mut self, ctl: &Controller) -> Result<bool> {
        self.bind(ctl)?;
        if !ctl.undo_stack().is_dirty()
            || ctl.undo_stack().in_gesture()
            || ctl.plugin_changes_pending()
            || self.write.is_some()
            || self.checkpointed(ctl)
        {
            return Ok(false);
        }
        self.start(ctl, Instant::now())?;
        Ok(true)
    }

    fn start(&mut self, ctl: &Controller, now: Instant) -> Result<()> {
        let source = self.source.clone();
        let revision = ctl.document_revision();
        let rate = ctl.render_rate();
        let doc = ctl.project().clone();
        // Keep this exact generation alive across further edits or shutdown.
        let drums = super::drums::pending(&doc)?;
        let extensions = ctl.extensions().clone();
        self.last_time = timestamp().max(
            self.last_time
                .checked_add(1)
                .context("snapshot time overflow")?,
        );
        let time = self.last_time;
        self.write = Some(
            Builder::new()
                .name("rune-checkpoint".into())
                .spawn(move || {
                    drums.publish()?;
                    let path = identity::publish(&source, time, &doc, &extensions)?;
                    // Persist edits even if an external drive was disconnected.
                    // Resident PCM is not proof the checkpoint can be reopened.
                    let media = project::admission(&doc, rate, &path)
                        .map(drop)
                        .with_context(|| format!(
                            "Edits saved in {}; audio unavailable or changed. Restore the original media before reopening",
                            path.display()
                        ));
                    Ok(Written { checkpoint: (revision, doc), media })
                })?,
        );
        self.was_dirty = true;
        self.last_start = Some(now);
        self.due = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Result<Self> {
            let dir = std::env::temp_dir().join(format!("rune-recovery-{}", ProjectId::new()));
            fs::create_dir(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn settle(state: &mut Recovery, ctl: &Controller) -> Result<()> {
        let start = Instant::now();
        loop {
            state.poll(ctl, Instant::now())?;
            if state.scan.is_none() && state.write.is_none() {
                return Ok(());
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn failed_welcome_save_as_preserves_edits_and_retry_restores_discovery() -> Result<()> {
        let folder = Folder::new()?;
        let placeholder = folder.0.join("welcome.rizz");
        let occupied = Controller::create(&folder.0.join("occupied.rizz"))?;
        let protected = fs::read(&occupied)?;
        let mut ctl = Controller::welcome_blank(&placeholder, true)?;
        ctl.set_tempo(147.)?;
        assert!(ctl.undo_stack().is_dirty());
        let edited = ctl.project().clone();
        let revision = ctl.document_revision();

        assert!(ctl.save_as(&occupied).is_err());
        assert_eq!(fs::read(&occupied)?, protected);
        assert!(!placeholder.try_exists()?);
        assert_eq!(ctl.source(), placeholder.as_path());
        assert_eq!(ctl.project(), &edited);
        assert_eq!(ctl.document_revision(), revision);
        assert!(ctl.undo_stack().is_dirty());
        assert!(ctl.history.opened_digest.is_none());

        // Bind only after failure: an existing binding would skip discovery anyway.
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        assert!(state.candidate().is_none());

        let saved = folder.0.join("retry.rizz");
        ctl.save_as(&saved)?;
        assert_eq!(fs::canonicalize(ctl.source())?, fs::canonicalize(&saved)?);
        assert!(!ctl.undo_stack().is_dirty());
        assert!(ctl.history.opened_digest.is_some());
        let reopened = Controller::open(&saved, true)?;
        assert_eq!(reopened.project(), &edited);
        assert!(!reopened.undo_stack().is_dirty());
        drop(reopened);

        // The original controller must now require the saved file on rebind.
        fs::rename(&saved, folder.0.join("moved.rizz"))?;
        let error = settle(&mut state, &ctl).unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::NotFound
        );
        assert!(!placeholder.try_exists()?);
        assert_eq!(fs::read(&occupied)?, protected);
        Ok(())
    }

    #[test]
    fn welcome_skips_discovery_but_missing_saved_original_still_errors() -> Result<()> {
        let folder = Folder::new()?;
        let placeholder = folder.0.join("welcome.rizz");
        let mut ctl = Controller::welcome_blank(&placeholder, true)?;
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        assert!(!placeholder.exists());
        let saved = folder.0.join("song.rizz");
        ctl.save_as(&saved)?;
        fs::rename(&saved, folder.0.join("moved.rizz"))?;
        let error = settle(&mut state, &ctl).unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::NotFound
        );
        Ok(())
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn second_open_of_same_path_gets_its_own_writer_and_offer() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Session.rizz"))?;
        let original = fs::read(&source)?;
        let mut a = Controller::open(&source, true)?;
        let mut b = Controller::open(&source, true)?;
        a.set_tempo(141.)?;
        b.set_tempo(158.)?;
        assert_eq!(a.document_revision(), b.document_revision());
        let mut state = Recovery::default();
        assert!(state.snapshot(&a)?);
        // The first result is ready but still occupies the writer slot. A new
        // session cannot inherit that slot, its scheduling delay or dismissal.
        state.dismiss();
        let limit = Instant::now() + Duration::from_secs(10);
        while !state.write.as_ref().unwrap().is_finished() {
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(2));
        }
        let sources = std::slice::from_ref(&source);
        let first = recent_candidate(sources).unwrap();
        let protected = fs::read(&first)?;
        assert!(state.snapshot(&b)?);
        settle(&mut state, &b)?;
        assert!(state.checkpointed(&b) && !state.checkpointed(&a));
        assert_eq!(state.candidate(), Some(first.as_path()));
        let second = recent_candidate(sources).unwrap();
        assert_ne!(first, second);
        assert_eq!(project::load(&first)?.document, *a.project());
        assert_eq!(project::load(&second)?.document, *b.project());
        assert_eq!(fs::read(first)?, protected);
        assert_eq!(fs::read(source)?, original);
        Ok(())
    }

    #[test]
    fn replaced_same_project_checkpoint_cannot_hide_the_last_good_take() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Takes.rizz"))?;
        let baseline = fs::read(&source)?;
        let mut ctl = Controller::open(&source, true)?;
        let original = ctl.project().clone();
        let mut state = Recovery::default();
        let sources = std::slice::from_ref(&source);
        ctl.set_tempo(133.)?;
        assert!(state.snapshot(&ctl)?);
        settle(&mut state, &ctl)?;
        let first = recent_candidate(sources).unwrap();
        let first_bytes = fs::read(&first)?;
        ctl.set_tempo(166.)?;
        assert!(state.snapshot(&ctl)?);
        settle(&mut state, &ctl)?;
        let latest = recent_candidate(sources).unwrap();
        assert_ne!(latest, first);
        let displaced = folder.0.join("Displaced.rizz");
        fs::rename(&latest, &displaced)?;

        // An older valid edit under the new name must not win. A copy of the
        // saved original there must not masquerade as an intentional revert.
        for replacement in [&first_bytes, &baseline] {
            fs::write(&latest, replacement)?;
            assert_eq!(recent_candidate(sources).as_ref(), Some(&first));
            assert_eq!(
                discover(&source, &original, u128::MAX)?.as_ref(),
                Some(&first)
            );
            assert_eq!(fs::read(&latest)?, *replacement);
        }
        // Check the exact generation Open decoded, even if the pathname is
        // repaired after opening and before the first UI recovery poll.
        let swapped = Controller::open_preserving(&latest, true);
        fs::rename(&latest, folder.0.join("Replacement.rizz"))?;
        fs::rename(&displaced, &latest)?;
        let error = swapped
            .err()
            .expect("Open must reject a substituted checkpoint before installing the session");
        assert!(format!("{error:#}").contains("Checkpoint identity changed"));
        assert_eq!(recent_candidate(sources).as_ref(), Some(&latest));
        assert_eq!(project::load(&latest)?.document, *ctl.project());
        assert_eq!(fs::read(first)?, first_bytes);
        assert_eq!(fs::read(source)?, baseline);
        Ok(())
    }

    #[test]
    fn ordinary_writes_cannot_claim_a_checkpoint_or_switch_the_dirty_session() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Mix.rizz"))?;
        let baseline = fs::read(&source)?;
        let mut ctl = Controller::open_preserving(&source, true)?;
        let id = ctl.project().meta().id;
        ctl.set_tempo(142.)?;
        let edit = ctl.project().clone();
        let legacy = destination(&source, id, timestamp());
        let invalid = tagged_path(
            &source,
            id,
            timestamp(),
            "00000000-0000-8000-8000-000000000000".parse()?,
        );
        for path in [legacy.clone(), legacy.with_extension("RIZZ"), invalid] {
            assert!(ctl.save_as_verified(&path).is_err());
            assert!(ctl.save_copy_to(&path).is_err());
            assert!(Controller::create(&path).is_err());
            assert!(!path.try_exists()?);
            assert_eq!(ctl.source(), source);
            assert!(ctl.undo_stack().is_dirty() && Arc::ptr_eq(ctl.project(), &edit));
        }
        assert_eq!(fs::read(&source)?, baseline);
        assert!(recent_offers(std::slice::from_ref(&source)).is_empty());
        let real = identity::publish(&source, timestamp(), &edit, ctl.extensions())?;
        assert_eq!(recent_candidate(&[source]), Some(real));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn contested_checkpoint_link_preserves_earlier_take_and_outside_file() -> Result<()> {
        let folder = Folder::new()?;
        let outside = Folder::new()?;
        let source = Controller::create(&folder.0.join("Mix.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let original = ctl.project().clone();
        ctl.set_tempo(144.)?;
        let first = identity::publish(&source, timestamp(), ctl.project(), ctl.extensions())?;
        let protected = fs::read(&first)?;
        ctl.set_tempo(155.)?;
        let time = timestamp();
        let latest = identity::publish(&source, time, ctl.project(), ctl.extensions())?;
        let other = outside.0.join("Other.rizz");
        fs::rename(&latest, &other)?;
        let bytes = fs::read(&other)?;
        // Even a valid checksum at the expected name cannot authorize a link.
        std::os::unix::fs::symlink(&other, &latest)?;
        assert!(identity::publish(&source, time, ctl.project(), ctl.extensions()).is_err());
        assert_eq!(fs::read_link(&latest)?, other);
        assert_eq!(fs::read(other)?, bytes);
        assert_eq!(
            discover(&source, &original, u128::MAX)?.as_ref(),
            Some(&first)
        );
        assert_eq!(recent_candidate(&[source]).as_ref(), Some(&first));
        assert_eq!(fs::read(first)?, protected);
        Ok(())
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn moved_backup_keeps_relative_audio_and_its_own_checkpoint_family() -> Result<()> {
        let folder = Folder::new()?;
        let dir = folder.0.join("Session");
        fs::create_dir(&dir)?;
        let source = Controller::create(&dir.join("Original.rizz"))?;
        let wav = dir.join("break.wav");
        fs::write(
            &wav,
            include_bytes!("../../../../examples/afterglow/break.wav"),
        )?;
        {
            let mut ctl = Controller::open(&source, true)?;
            let track = ctl.project().tracks()[0].id();
            ctl.import_audio(&wav, track, 0)?;
            let mut target = ctl.save_as_verified(&dir.join("Mix.rizz"))?.unwrap();
            ctl.set_tempo(139.)?;
            target.save(&mut ctl)?;
        }
        let backup = fs::read_dir(&dir)?
            .flatten()
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("Rune Backup Mix [")
            })
            .context("missing Mix backup")?
            .path();
        let bytes = fs::read(&backup)?;
        {
            let mut ctl = Controller::open(&backup, true)?;
            ctl.set_tempo(154.)?;
            identity::publish(&backup, timestamp(), ctl.project(), ctl.extensions())?;
        }
        let moved = folder.0.join("Moved");
        fs::rename(dir, &moved)?;
        assert!(!wav.exists());
        let relocated = moved.join(backup.file_name().unwrap());
        let offers = recent_offers(&[moved.join("Mix.rizz"), relocated.clone()]);
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].source, relocated);
        let recovered = Controller::open(&offers[0].checkpoint, true)?;
        assert_eq!(recovered.project().tempo().get(), 154.);
        let media = recovered.project().tracks()[0].clips()[0].media();
        assert_eq!(recovered.native_audio(media).unwrap().frames(), 192_000);
        assert_eq!(fs::read(relocated)?, bytes);
        Ok(())
    }

    #[test]
    fn simultaneous_generations_never_replace_one_another_or_legacy_input() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Duo.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let id = ctl.project().meta().id;
        ctl.set_tempo(139.)?;
        let legacy = destination(&source, id, timestamp());
        let copy = ctl.save_copy_to(folder.0.join("Legacy input.rizz"))?;
        fs::copy(copy, &legacy)?;
        assert_eq!(
            recent_candidate(std::slice::from_ref(&source)).as_ref(),
            Some(&legacy)
        );
        let protected = fs::read(&legacy)?;
        let time = timestamp();
        let first = identity::publish(&source, time, ctl.project(), ctl.extensions())?;
        let bytes = fs::read(&first)?;
        ctl.set_tempo(174.)?;
        let second = identity::publish(&source, time, ctl.project(), ctl.extensions())?;
        assert_ne!(first, second);
        assert_eq!(project::load(&second)?.document, *ctl.project());
        assert_eq!(fs::read(first)?, bytes);
        assert_eq!(fs::read(legacy)?, protected);
        Ok(())
    }

    #[test]
    fn checkpoint_pins_old_beat_while_collected_copy_tracks_the_next_edit() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Session.rizz"))?;
        let original = fs::read(&source)?;
        let mut ctl = Controller::open(&source, true)?;
        let beat = ctl.add_drum_track()?;
        ctl.set_drum_step(beat, 0, 0, 55)?;
        let mut state = Recovery::default();
        assert!(state.snapshot(&ctl)?);
        ctl.set_drum_step(beat, 0, 0, 91)?;
        settle(&mut state, &ctl)?;
        let mut scan = Recovery::default();
        settle(&mut scan, &ctl)?;
        let checkpoint = Controller::open(scan.candidate().unwrap(), true)?;
        assert_eq!(checkpoint.drum_rack(beat)?.pads[0].steps[0], 55);
        let copy = Controller::open(ctl.collect_copy(&folder.0)?, true)?;
        assert_eq!(copy.drum_rack(beat)?.pads[0].steps[0], 91);
        assert!(ctl.undo()?);
        assert_eq!(ctl.drum_rack(beat)?.pads[0].steps[0], 55);
        assert_eq!(fs::read(source)?, original);
        Ok(())
    }

    #[test]
    #[cfg(feature = "workspace-experimental")]
    fn stopped_first_commit_survives_loss_of_all_process_state() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Session.rizz"))?;
        let original = fs::read(&source)?;
        let mut ctl = Controller::open_preserving(&source, true)?;
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        assert!(state.next_wake().is_none());
        let start = Instant::now();
        ctl.begin_gesture("Tempo");
        ctl.set_tempo(142.)?;
        state.poll(&ctl, start)?;
        assert!(state.write.is_none() && state.next_wake().is_none());
        ctl.set_tempo(157.)?;
        ctl.end_gesture();
        state.poll(&ctl, start)?;
        assert!(state.write.is_some());
        assert_eq!(state.next_wake_at(start), Some(Duration::from_millis(150)));
        // Wait only for durable publication, never a UI harvest or close hook.
        state.write.take().unwrap().join().unwrap()?;
        assert!(ctl.undo_stack().is_dirty());
        drop(state);
        drop(ctl);

        let offers = recent_offers(std::slice::from_ref(&source));
        assert_eq!(offers.len(), 1);
        let reopened = Controller::open_preserving(&source, true)?;
        let mut scan = Recovery::default();
        settle(&mut scan, &reopened)?;
        assert_eq!(scan.candidate(), Some(offers[0].checkpoint.as_path()));
        let recovered = Controller::open_preserving(&offers[0].checkpoint, true)?;
        assert_eq!(recovered.project().tempo().get(), 157.);
        assert_eq!(fs::read(&source)?, original);
        Ok(())
    }

    #[test]
    #[cfg(feature = "workspace-experimental")]
    fn later_edits_do_not_restart_the_deadline_or_publish_a_drag() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Burst.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        let start = Instant::now();
        ctl.set_tempo(123.)?;
        state.poll(&ctl, start)?;
        ctl.set_tempo(124.)?;
        // The worker holds the earlier immutable document until harvested.
        settle(&mut state, &ctl)?;
        assert_eq!(state.next_wake_at(start), Some(Duration::from_secs(10)));
        let first = recent_candidate(std::slice::from_ref(&source)).unwrap();
        let bytes = fs::read(&first)?;
        assert_eq!(project::load(&first)?.document.tempo().get(), 123.);
        for second in 1..10 {
            ctl.set_tempo(124. + second as f64)?;
            state.poll(&ctl, start + Duration::from_secs(second))?;
            assert!(state.write.is_none());
        }
        ctl.begin_gesture("Tempo");
        ctl.set_tempo(160.)?;
        let due = start + Duration::from_secs(10);
        state.poll(&ctl, due)?;
        assert!(state.write.is_none() && state.next_wake_at(due).is_none());
        ctl.set_tempo(166.)?;
        ctl.end_gesture();
        state.poll(&ctl, due)?;
        assert!(state.write.is_some());
        settle(&mut state, &ctl)?;
        let last = recent_candidate(&[source]).unwrap();
        assert_ne!(first, last);
        assert_eq!(fs::read(first)?, bytes);
        assert_eq!(project::load(&last)?.document.tempo().get(), 166.);
        assert!(state.next_wake().is_none());
        Ok(())
    }

    #[test]
    fn failed_writer_is_visible_and_retries_the_latest_revision() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Retry.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        ctl.set_tempo(141.)?;
        state.write = Some(std::thread::spawn(|| Err(anyhow!("disk full"))));
        let limit = Instant::now() + Duration::from_secs(10);
        while !state.write.as_ref().unwrap().is_finished() {
            assert!(Instant::now() < limit);
            std::thread::yield_now();
        }
        let notice = state.tick(&ctl).expect("failure must surface");
        assert!(notice.contains("disk full") && notice.contains("Save As"));
        assert_eq!(state.failure(), Some(notice.as_str()));
        let retry = state.due.unwrap();
        assert!(
            state
                .next_wake()
                .is_some_and(|d| d <= Duration::from_secs(5))
        );
        ctl.set_tempo(152.)?;
        state.poll(&ctl, retry - Duration::from_millis(1))?;
        assert!(state.write.is_none());
        state.poll(&ctl, retry)?;
        assert!(state.write.is_some());
        assert_eq!(state.failure(), Some(notice.as_str()));
        settle(&mut state, &ctl)?;
        assert_eq!(state.failure(), None);
        let offer = recent_candidate(&[source]).unwrap();
        assert_eq!(project::load(&offer)?.document.tempo().get(), 152.);
        Ok(())
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn late_checkpoint_failure_after_save_leaves_clean_session_quiet() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Saved.rizz"))?;
        let mut ctl = Controller::open_preserving(&source, true)?;
        let mut target = crate::controller::save::SaveTarget::adopt(&ctl)?;
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        ctl.set_tempo(151.)?;
        let (release, wait) = std::sync::mpsc::channel::<()>();
        state.write = Some(std::thread::spawn(move || {
            let _ = wait.recv();
            Err(anyhow!("late disk failure"))
        }));
        assert!(!state.tick_result(&ctl)?);
        assert!(ctl.undo_stack().is_dirty());
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        assert!(!state.tick_result(&ctl)?);
        assert!(state.write.is_some());
        drop(release);
        let limit = Instant::now() + Duration::from_secs(10);
        while state.write.is_some() {
            assert!(Instant::now() < limit);
            assert!(!state.tick_result(&ctl)?);
            std::thread::yield_now();
        }
        assert_eq!(state.failure(), None);
        assert_eq!(state.next_wake(), None);
        assert!(!ctl.undo_stack().is_dirty());
        assert_eq!(project::load(&source)?.document.tempo().get(), 151.);
        Ok(())
    }

    #[test]
    fn clean_session_still_reports_discovery_failure() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Scan.rizz"))?;
        let ctl = Controller::open(&source, true)?;
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        let missing = folder.0.join("Missing.rizz");
        let doc = ctl.project().clone();
        state.scan = Some(std::thread::spawn(move || {
            discover(&missing, &doc, timestamp()).context("scan failed")
        }));
        let limit = Instant::now() + Duration::from_secs(10);
        while !state.scan.as_ref().unwrap().is_finished() {
            assert!(Instant::now() < limit);
            std::thread::yield_now();
        }
        let error = state.tick_result(&ctl).unwrap_err();
        assert_eq!(error.to_string(), "scan failed");
        assert!(!state.tick_result(&ctl)?);
        let expected = format!("Recovery: {error:#}");
        assert_eq!(state.failure(), Some(expected.as_str()));
        Ok(())
    }

    #[test]
    fn delayed_publication_cannot_revive_an_edit_from_before_save() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Late.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let baseline = ctl.project().clone();
        ctl.set_tempo(181.)?;
        // Simulate a capture before Save whose worker publishes afterwards.
        let captured = fs::metadata(&source)?
            .modified()?
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            - 1;
        let path = destination(&source, baseline.meta().id, captured);
        let copy = ctl.save_copy_to(folder.0.join("Delayed input.rizz"))?;
        fs::copy(copy, &path)?;
        assert!(discover(&source, &baseline, u128::MAX)?.is_none());
        assert!(recent_offers(&[source]).is_empty());
        assert_eq!(project::load(&path)?.document.tempo().get(), 181.);
        Ok(())
    }

    #[test]
    fn dirty_interval_coalesces_and_save_as_scopes_offers() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("take.a.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let track = ctl.project().tracks()[0].id();
        let mut state = Recovery::default();
        assert!(!state.snapshot(&ctl)?);
        settle(&mut state, &ctl)?;
        ctl.set_pan(track, 0.25)?;
        let start = Instant::now();
        state.poll(&ctl, start)?;
        if !cfg!(feature = "workspace-experimental") {
            assert_eq!(state.next_wake_at(start), Some(Duration::from_secs(120)));
            state.poll(&ctl, start + Duration::from_secs(119))?;
            assert!(state.write.is_none());
            state.poll(&ctl, start + Duration::from_secs(120))?;
        }
        assert!(state.write.is_some());
        assert!(!state.snapshot(&ctl)?);
        settle(&mut state, &ctl)?;
        assert!(ctl.undo_stack().is_dirty());
        assert!(!state.snapshot(&ctl)?);
        assert!(ctl.undo()?);
        assert!(!state.snapshot(&ctl)?);
        assert_eq!(fs::read_dir(&folder.0)?.count(), 2);
        let mut reopened = Recovery::default();
        settle(&mut reopened, &ctl)?;
        let offer = reopened.candidate().unwrap().to_owned();
        ctl.save_as(&folder.0.join("take.b.rizz"))?;
        settle(&mut reopened, &ctl)?;
        assert!(reopened.candidate().is_none());
        assert!(offer.exists());
        Ok(())
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn undo_after_in_place_save_refreshes_an_older_checkpoint() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("Session.rizz"))?;
        let mut ctl = Controller::open_preserving(&source, true)?;
        let mut target = crate::controller::save::SaveTarget::adopt(&ctl)?;
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        ctl.set_tempo(150.)?;
        let take = ctl.project().clone();
        assert!(state.snapshot(&ctl)?);
        settle(&mut state, &ctl)?;
        let sources = std::slice::from_ref(&source);
        let old = recent_candidate(sources).unwrap();

        ctl.set_tempo(177.)?;
        target.save(&mut ctl)?;
        // Force distinct mtimes even on a coarse filesystem.
        fs::OpenOptions::new()
            .write(true)
            .open(&old)?
            .set_modified(fs::metadata(&source)?.modified()? - Duration::from_secs(60))?;
        assert!(recent_candidate(sources).is_none());
        assert!(ctl.undo()? && ctl.undo_stack().is_dirty());
        assert!(Arc::ptr_eq(&take, ctl.project()));
        let now = Instant::now();
        state.poll(&ctl, now)?;
        state.poll(&ctl, now + Duration::from_secs(120))?;
        settle(&mut state, &ctl)?;

        let fresh = recent_candidate(sources).context("undo missing from recovery")?;
        assert_ne!(fresh, old);
        assert_eq!(project::load(&fresh)?.document.tempo().get(), 150.);
        assert_eq!(project::load(&source)?.document.tempo().get(), 177.);
        assert!(!state.snapshot(&ctl)?);
        Ok(())
    }

    #[test]
    fn newest_file_wins_across_projects_even_with_reversed_names_and_generations() -> Result<()> {
        let folder = Folder::new()?;
        let mut pairs = Vec::new();
        for (name, bpm) in [("Alpha.rizz", 91.), ("Zeta.rizz", 177.)] {
            let source = Controller::create(&folder.0.join(name))?;
            let mut ctl = Controller::open(&source, true)?;
            let mut state = Recovery::default();
            settle(&mut state, &ctl)?;
            ctl.set_tempo(bpm)?;
            assert!(state.snapshot(&ctl)?);
            settle(&mut state, &ctl)?;
            let offer = recent_offers(std::slice::from_ref(&source)).pop().unwrap();
            pairs.push((source, offer.checkpoint, bpm));
        }
        let now = SystemTime::now();
        let hour = Duration::from_secs(3600);
        let set_time = |path: &Path, time| {
            fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .set_modified(time)
        };
        for (source, _, _) in &pairs {
            set_time(source, now - hour * 3)?;
        }
        for newest in [0, 1] {
            set_time(&pairs[1 - newest].1, now - hour * 2)?;
            set_time(&pairs[newest].1, now)?;
            for first in [0, 1] {
                let entries = [
                    pairs[first].0.clone(),
                    pairs[1 - first].0.clone(),
                    pairs[first].0.clone(),
                ];
                let offers = recent_offers(&entries);
                assert_eq!(offers.len(), 2);
                for (offer, i) in offers.iter().zip([newest, 1 - newest]) {
                    assert_eq!(offer.source, pairs[i].0);
                    assert_eq!(offer.checkpoint, pairs[i].1);
                    assert_eq!(
                        project::load(&offer.checkpoint)?.document.tempo().get(),
                        pairs[i].2
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn recent_offer_is_the_newest_verified_edit_not_the_first_directory_entry() -> Result<()> {
        let a = Folder::new()?;
        let b = Folder::new()?;
        let source = Controller::create(&a.0.join("Mix.v1.rizz"))?;
        let other = Controller::create(&b.0.join("Mix.v1.rizz"))?;
        let original = fs::read(&source)?;
        let mut ctl = Controller::open(&source, true)?;
        let id = ctl.project().meta().id;
        let mut state = Recovery::default();
        settle(&mut state, &ctl)?;
        ctl.set_tempo(150.)?;
        assert!(state.snapshot(&ctl)?);
        settle(&mut state, &ctl)?;
        let old = recent_candidate(std::slice::from_ref(&source)).unwrap();
        let mut second = Controller::open(&other, true)?;
        let mut second_state = Recovery::default();
        settle(&mut second_state, &second)?;
        second.set_tempo(165.)?;
        assert!(second_state.snapshot(&second)?);
        settle(&mut second_state, &second)?;
        state.last_time = state.last_time.max(second_state.last_time);
        ctl.set_tempo(177.)?;
        assert!(state.snapshot(&ctl)?);
        settle(&mut state, &ctl)?;
        let latest = discover(&source, &project::load(&source)?.document, u128::MAX)?.unwrap();
        assert_ne!(old, latest);
        let saved = fs::read(&latest)?;
        fs::write(destination(&source, id, state.last_time + 1), b"torn")?;
        fs::copy(&other, destination(&source, id, state.last_time + 2))?;
        fs::copy(&latest, destination(&source, id, u128::MAX))?;
        fs::create_dir(destination(&source, id, state.last_time + 3))?;
        fs::copy(&latest, a.0.join("Mix.v1.rizz.rune_invalid.rizz"))?;
        fs::copy(
            &latest,
            destination(&a.0.join("No.rizz"), id, state.last_time + 4),
        )?;
        for entries in [[source.clone(), other.clone()], [other, source.clone()]] {
            let offer = recent_candidate(&entries).unwrap();
            assert_eq!(offer, latest);
            assert_eq!(project::load(&offer)?.document.tempo().get(), 177.);
        }
        assert_eq!(fs::read(&latest)?, saved);
        assert_eq!(fs::read(&source)?, original);
        // A later valid checkpoint equal to the saved document suppresses
        // earlier edits; never resurrect a reverted take.
        fs::copy(&source, destination(&source, id, state.last_time + 5))?;
        assert_eq!(recent_candidate(&[source]), None);
        Ok(())
    }

    #[test]
    fn unavailable_external_audio_warns_once_and_restoring_it_recovers_edits() -> Result<()> {
        let folder = Folder::new()?;
        let external = Folder::new()?;
        let wav = external.0.join("break.wav");
        let bytes = include_bytes!("../../../../examples/afterglow/break.wav");
        fs::write(&wav, bytes)?;
        let source = Controller::create(&folder.0.join("Mix.rizz"))?;
        let original = fs::read(&source)?;
        let mut ctl = Controller::open(&source, true)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_audio(&wav, track, 0)?;
        let mut state = Recovery::default();
        let mut changed = bytes.to_vec();
        changed[100] ^= 1;
        for (i, tempo) in [145., 152.].into_iter().enumerate() {
            if i == 0 {
                fs::remove_file(&wav)?;
            } else {
                fs::write(&wav, &changed)?;
            }
            ctl.set_tempo(tempo)?;
            assert!(state.snapshot(&ctl)?);
            let warning = settle(&mut state, &ctl).unwrap_err();
            assert!(format!("{warning:#}").contains("audio unavailable or changed"));
            settle(&mut state, &ctl)?;
            assert!(!state.snapshot(&ctl)? && state.next_wake().is_none());
            assert!(ctl.undo_stack().is_dirty());
            let save = folder.0.join("Copy.rizz");
            assert!(ctl.save_as_verified(&save).is_err());
            assert!(!save.exists() && ctl.source() == source);
            assert_eq!(fs::read(&source)?, original);
            let checkpoint = recent_candidate(std::slice::from_ref(&source)).unwrap();
            assert!(Controller::open(&checkpoint, true).is_err());
            fs::write(&wav, bytes)?;
            let reopened = Controller::open(&checkpoint, true)?;
            assert_eq!(reopened.project(), ctl.project());
        }
        Ok(())
    }

    #[test]
    fn repeated_recovery_preserves_input_snapshots_and_external_media() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("mix.rizz"))?;
        let original = fs::read(&source)?;
        let mut ctl = Controller::open(&source, true)?;
        let id = ctl.project().meta().id;
        let track = ctl.project().tracks()[0].id();
        let wav = folder.0.join("break.wav");
        fs::write(
            &wav,
            include_bytes!("../../../../examples/afterglow/break.wav"),
        )?;
        ctl.import_audio(&wav, track, 0)?;
        let mut state = Recovery::default();
        assert!(state.snapshot(&ctl)?);
        ctl.set_pan(track, 0.75)?;
        settle(&mut state, &ctl)?;
        let base = project::load(&source)?.document;
        let first = discover(&source, &base, u128::MAX)?.unwrap();
        let bytes = fs::read(&first)?;
        let mut recovered = Controller::open(&first, true)?;
        assert_ne!(recovered.project().tracks()[0].pan(), 0.75);
        let media = recovered.project().tracks()[0].clips()[0].media();
        assert_eq!(recovered.native_audio(media).unwrap().frames(), 192_000);
        settle(&mut state, &recovered)?;
        assert!(state.candidate().is_none());
        recovered.set_pan(track, -0.5)?;
        assert!(state.snapshot(&recovered)?);
        settle(&mut state, &recovered)?;
        let second = discover(&source, &base, u128::MAX)?.unwrap();
        assert_ne!(first, second);
        assert_eq!(project::load(&second)?.document.tracks()[0].pan(), -0.5);
        assert!(recovered.save_copy_to(&first).is_err());
        assert!(ctl.save_copy_to(&second).is_err());
        fs::write(destination(&source, id, state.last_time + 1), b"broken")?;
        let unrelated = Controller::create(&folder.0.join("Unrelated.rizz"))?;
        fs::copy(unrelated, destination(&source, id, state.last_time + 2))?;
        assert_eq!(discover(&source, &base, u128::MAX)?, Some(second.clone()));
        state.dismiss();
        assert!(second.exists());
        assert_eq!(fs::read(first)?, bytes);
        assert_eq!(fs::read(source)?, original);
        Ok(())
    }
}
