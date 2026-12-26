//! Drum prints are owned by the document and its session's resident cache.
//! Index only weak identities: neither a filename nor even a matching media
//! UUID in a reopened project grants permission to publish a file.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use anyhow::{Context, Result, bail, ensure};
use rizz_core::document::Blake3Hex;
use rizz_core::{Document, MediaId, MediaRef, ProjectId, Track};
use rizz_media::{DecodedBuffer, MediaCache};
use rizz_persist::paths::{MediaLocation, resolve_verified_media};

use super::DocumentController;
use crate::controller::generated::{Destination, regular};

#[cfg(test)]
mod tests;

struct Print {
    media: Weak<MediaRef>,
    native: Weak<DecodedBuffer>,
    cache: Weak<MediaCache>,
    published: bool,
}

// Snapshot workers don't borrow the controller. Take strong pins before
// dispatch, never hold this non-RT index lock across rendering or file IO.
fn index() -> MutexGuard<'static, BTreeMap<MediaId, Print>> {
    static PRINTS: Mutex<BTreeMap<MediaId, Print>> = Mutex::new(BTreeMap::new());
    PRINTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Print {
    fn owns(&self, media: &Arc<MediaRef>) -> bool {
        self.media.ptr_eq(&Arc::downgrade(media))
    }
}

pub(super) fn register(
    media: &Arc<MediaRef>,
    native: &Arc<DecodedBuffer>,
    cache: &Arc<MediaCache>,
) {
    let mut prints = index();
    prints.retain(|_, print| print.media.strong_count() != 0);
    prints.insert(
        media.id(),
        Print {
            media: Arc::downgrade(media),
            native: Arc::downgrade(native),
            cache: Arc::downgrade(cache),
            published: false,
        },
    );
}

pub(super) fn superseded(media: &Arc<MediaRef>, tracks: &[Arc<Track>]) -> bool {
    // One owner in the current media map and one in the draft. Any other
    // owner might be the clipboard: Paste requires membership in the current
    // map. Err on the side of retaining such sources (including shared undo
    // snapshots), never infer ownership from a path prefix.
    if Arc::strong_count(media) > 2 || !index().get(&media.id()).is_some_and(|p| p.owns(media)) {
        return false;
    }
    // Embedded recipes (including retained scores) can also reference media.
    let id = media.id().to_string();
    !tracks.iter().any(|track| {
        track
            .passthrough()
            .as_json()
            .is_some_and(|s| s.contains(&id))
            || track.clips().iter().any(|clip| {
                clip.media() == media.id()
                    || clip
                        .passthrough()
                        .as_json()
                        .is_some_and(|s| s.contains(&id))
            })
    })
}

pub(super) fn reference(
    ctl: &DocumentController,
    pcm: &[[f32; 2]],
    rate: u32,
    fresh: MediaId,
) -> Result<Arc<MediaRef>> {
    let mut hasher = blake3::Hasher::new();
    wave(&mut hasher, pcm.len(), rate, pcm.iter().copied())?;
    let hash = rizz_media::to_hex(&hasher.finalize());
    let matches = |m: &MediaRef| {
        m.content_hash() == &hash
            && m.native_rate() == rate
            && m.channels() == 2
            && m.length_frames() == pcm.len() as u64
    };
    // Reuse exact WAV bytes, not rack equality (tempo, renderer and rate
    // matter). The current document is verified on admission below. A prior
    // snapshot is eligible only in the same cache, never across sessions.
    let cache = Arc::downgrade(&ctl.audio.cache);
    let existing = ctl
        .project()
        .media()
        .values()
        .find(|m| matches(m))
        .cloned()
        .or_else(|| {
            index()
                .values()
                .filter(|p| p.cache.ptr_eq(&cache))
                .filter_map(|p| p.media.upgrade())
                .find(|m| matches(m))
        });
    if let Some(media) = existing {
        ensure!(
            ctl.audio.cache.contains(media.id(), ctl.render_rate()),
            "Missing resident drum print"
        );
        return Ok(media);
    }
    // Once undo and the previous session are gone, a backup or Save As may
    // still need that exact WAV. Give identical reprints a stable sibling
    // within this project family, but always stage a fresh resident identity.
    // The short key only locates a candidate; publication checks all bytes.
    let key = format!("{}:{}", ctl.project().meta().id, hash.as_str());
    let digest = blake3::hash(key.as_bytes()).to_hex();
    let owner = ctl.project().meta().id;
    let mut dest = Destination::new(
        ctl.source(),
        owner,
        &format!("Rune Drums {}.wav", &digest[..32]),
    )?;
    if existing_wave(dest.io_path(), &hash, pcm.len() as u64).is_err() {
        // A damaged or unrelated occupant must not strand future saves.
        dest = Destination::new(ctl.source(), owner, &format!("Rune Drums {fresh}.wav"))?;
        existing_wave(dest.io_path(), &hash, pcm.len() as u64)?;
    }
    Ok(Arc::new(
        MediaRef::new(fresh, dest.absolute()?, hash, 2, rate, pcm.len() as u64)?
            .with_path_relative(Some(dest.relative())),
    ))
}

/// Match project admission, accounting for not-yet-published WAVs at their
/// encoded length. Never waive a source check for an import or a loaded file.
pub(in crate::controller) fn check_sources(
    doc: &Document,
    source: &Path,
    fresh: Option<MediaId>,
    limit: u64,
) -> Result<()> {
    for media in doc.media().values() {
        let bytes = if fresh == Some(media.id())
            || index()
                .get(&media.id())
                .is_some_and(|p| p.owns(media) && !p.published)
        {
            media.length_frames() * 8 + 44
        } else {
            let resolved = resolve_verified_media(media, Some(source));
            #[cfg(feature = "manifold-experimental")]
            if matches!(&resolved, Err(_) | Ok(MediaLocation::Missing))
                && crate::controller::manifold::grain_voice::print::recipe::optional_source(
                    doc,
                    media.id(),
                )
            {
                continue;
            }
            match resolved? {
                MediaLocation::Absolute(p) | MediaLocation::Relative(p) => p.metadata()?.len(),
                MediaLocation::Missing => bail!("Existing audio source missing"),
            }
        };
        ensure!(
            bytes <= limit,
            "Existing source would exceed the new snapshot limit"
        );
    }
    Ok(())
}

/// Read-only: media ids that are in-memory drum prints not yet on disk.
/// Neither review nor collection publishes a pending source file.
pub(in crate::controller) fn pending_ids(doc: &Document) -> Vec<MediaId> {
    let prints = index();
    doc.media()
        .values()
        .filter_map(|media| {
            (prints
                .get(&media.id())
                .is_some_and(|print| print.owns(media) && !print.published))
            .then_some(media.id())
        })
        .collect()
}

pub(in crate::controller) struct Pending {
    owner: ProjectId,
    pins: Vec<(Arc<MediaRef>, Arc<DecodedBuffer>)>,
}

pub(in crate::controller) fn pending(doc: &Document) -> Result<Pending> {
    let prints = index();
    let mut pins = Vec::new();
    for media in doc.media().values() {
        if let Some(print) = prints.get(&media.id())
            && print.owns(media)
            && !print.published
        {
            pins.push((
                media.clone(),
                print
                    .native
                    .upgrade()
                    .context("Missing pending drum print")?,
            ));
        }
    }
    Ok(Pending {
        owner: doc.meta().id,
        pins,
    })
}

impl Pending {
    /// Only a live, identity-pinned drum print may supply an absent WAV.
    /// Retain the source ownership and collision checks used by publication.
    pub(in crate::controller) fn collection_wave(
        &self,
        media: &Arc<MediaRef>,
        limit: u64,
    ) -> Result<Option<Vec<u8>>> {
        let Some((_, native)) = self.pins.iter().find(|(pin, _)| Arc::ptr_eq(pin, media)) else {
            return Ok(None);
        };
        let dest = Destination::resume(self.owner, media)?;
        if existing_wave(dest.io_path(), media.content_hash(), media.length_frames())? {
            dest.check()?;
            return Ok(None);
        }
        let len = native
            .frames()
            .checked_mul(8)
            .and_then(|n| n.checked_add(44))
            .context("Drum print size overflow")?;
        ensure!(
            u64::try_from(len)? <= limit && u32::try_from(len).is_ok(),
            "Drum print exceeds snapshot budget"
        );
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .context("Cannot allocate drum print snapshot")?;
        let samples = native
            .channel(0)
            .iter()
            .zip(native.channel(1))
            .map(|(&l, &r)| [l, r]);
        wave(&mut bytes, native.frames(), native.sample_rate(), samples)?;
        ensure!(
            bytes.len() == len
                && rizz_media::to_hex(&blake3::hash(&bytes)) == *media.content_hash(),
            "Drum print verification failed"
        );
        // A Save or checkpoint can publish this very pin while we encode it.
        // Recheck the path and owner, then commit to the in-memory snapshot
        // only if it is still the registered, unpublished generation. Never
        // hold the index across encoding, filesystem access or verification.
        let present = existing_wave(dest.io_path(), media.content_hash(), media.length_frames())?;
        dest.check()?;
        let published = {
            let prints = index();
            let current = prints
                .get(&media.id())
                .filter(|p| p.owns(media) && p.native.ptr_eq(&Arc::downgrade(native)))
                .context("Pending drum print owner changed")?;
            current.published
        };
        if present || published {
            // A formerly pending file must now pass normal disk admission.
            return Ok(None);
        }
        Ok(Some(bytes))
    }

    pub(in crate::controller) fn publish(self) -> Result<()> {
        for (media, native) in self.pins {
            publish(self.owner, &media, &native)?;
            if let Some(print) = index().get_mut(&media.id())
                && print.owns(&media)
            {
                print.published = true;
            }
        }
        Ok(())
    }
}

// Only absence permits create-new publication. An existing file can be
// referenced read-only, never replaced, renamed or claimed for cleanup.
fn existing_wave(path: &Path, hash: &Blake3Hex, frames: u64) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    ensure!(
        regular(&metadata)
            && metadata.len() == frames * 8 + 44
            && rizz_media::to_hex(&rizz_media::hash_file(path)?) == *hash,
        "Drum destination occupied: {}",
        path.display()
    );
    Ok(true)
}

fn publish(owner: ProjectId, media: &MediaRef, native: &DecodedBuffer) -> Result<()> {
    let dest = Destination::resume(owner, media)?;
    let path = dest.io_path();
    let already_published = || existing_wave(path, media.content_hash(), media.length_frames());
    if already_published()? {
        return dest.check();
    }
    let (stage, file) = dest.scratch()?;
    let samples = native
        .channel(0)
        .iter()
        .zip(native.channel(1))
        .map(|(&l, &r)| [l, r]);
    wave(&file, native.frames(), native.sample_rate(), samples)?;
    file.sync_all()?;
    drop(file);
    stage.verify()?;
    ensure!(
        rizz_media::to_hex(&rizz_media::hash_file(&stage.path)?) == *media.content_hash(),
        "Drum print verification failed"
    );
    // Recovery and Save can race. A second publisher can only succeed if
    // it sees the same complete, verified, regular file. Never replace it.
    dest.check()?;
    if let Err(err) = fs::hard_link(&stage.path, path) {
        if err.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(err.into());
        }
        ensure!(already_published()?, "Drum destination disappeared");
    } else {
        stage.verify_at(path)?;
    }
    dest.check()
}

fn wave(
    out: impl Write,
    frames: usize,
    rate: u32,
    samples: impl Iterator<Item = [f32; 2]>,
) -> Result<()> {
    let mut out = BufWriter::new(out);
    let bytes = u32::try_from(frames * 8)?;
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + bytes).to_le_bytes())?;
    out.write_all(b"WAVEfmt \x10\0\0\0\x03\0\x02\0")?;
    out.write_all(&rate.to_le_bytes())?;
    out.write_all(&(rate * 8).to_le_bytes())?;
    out.write_all(b"\x08\0\x20\0data")?;
    out.write_all(&bytes.to_le_bytes())?;
    for sample in samples.flatten() {
        out.write_all(&sample.to_le_bytes())?;
    }
    out.flush()?;
    Ok(())
}
