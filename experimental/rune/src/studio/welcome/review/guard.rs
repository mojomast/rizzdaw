//! Worker-only admission for the optional preview. Opening a project is a
//! separate, explicit decision; preview must never try its absolute fallback.
use super::{ProjectId, RecentOffer};
use anyhow::{Context, Result, ensure};
use rizz_persist::{container, paths::canonical_path};
use std::{
    fs::{self, File, Metadata},
    io::Read,
    path::{Path, PathBuf},
    sync::Weak,
    time::SystemTime,
};

const PROJECT_LIMIT: u64 = 16 << 20;
const CHANGED: &str =
    "Project or checkpoint changed. Go back, dismiss offers, then use Find recovery.";

pub(in crate::welcome) fn plain(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        } // reparse point
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.is_file() && meta.nlink() != 1 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn regular(path: &Path, limit: u64) -> Result<(File, Metadata)> {
    let before = fs::symlink_metadata(path)?;
    ensure!(
        plain(&before) && before.is_file() && before.len() <= limit,
        "Linked, non-regular or oversized file"
    );
    let file = File::open(path)?;
    let opened = file.metadata()?;
    ensure!(
        plain(&opened) && opened.is_file() && before.len() == opened.len(),
        CHANGED
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            (before.dev(), before.ino()) == (opened.dev(), opened.ino()),
            CHANGED
        );
    }
    Ok((file, opened))
}

pub(in crate::welcome) fn project(path: &Path) -> Result<(Vec<u8>, SystemTime)> {
    let (mut file, meta) = regular(path, PROJECT_LIMIT)?;
    // Use the checked length, even if a concurrent writer grows the file.
    let mut bytes = vec![0; meta.len() as usize];
    file.read_exact(&mut bytes)?;
    ensure!(file.metadata()?.len() == meta.len(), CHANGED);
    if container::has_magic(&bytes) {
        ensure!(
            container::read_header(&bytes)?.uncompressed_len <= PROJECT_LIMIT,
            "Project too large for audio review"
        );
    }
    Ok((bytes, meta.modified()?))
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Pin {
    pub(super) folder: PathBuf,
    pub(super) hashes: [blake3::Hash; 2],
    pub(super) modified: SystemTime,
}

impl Pin {
    // Capture both digests on the discovery worker, before exposing Review.
    // This also protects legacy generations whose token isn't a checksum.
    pub(crate) fn capture(offer: &RecentOffer) -> Result<Self> {
        let folder = canonical_path(offer.source.parent().context(CHANGED)?)?;
        ensure!(offer.source.parent() == offer.checkpoint.parent(), CHANGED);
        let digest = |path: &Path| -> Result<_> {
            let (bytes, modified) = project(path)?;
            Ok((blake3::hash(&bytes), modified))
        };
        let (original, modified) = digest(&offer.source)?;
        let (checkpoint, written) = digest(&offer.checkpoint)?;
        ensure!(written == offer.modified && written >= modified, CHANGED);
        Ok(Self {
            folder,
            hashes: [original, checkpoint],
            modified,
        })
    }

    pub(super) fn decode(
        &self,
        path: &Path,
        index: usize,
    ) -> Result<std::sync::Arc<rizz_core::Document>> {
        let (bytes, _) = project(path)?;
        ensure!(blake3::hash(&bytes) == self.hashes[index], CHANGED);
        Ok(rizz_persist::project::decode_any(&bytes, &rizz_persist::NoCodec)?.document)
    }

    pub(super) fn checked(&self, offer: &RecentOffer, alive: &Weak<()>) -> Result<()> {
        ensure!(alive.strong_count() != 0, "Review closed");
        // Only skip the exact rejected inputs from discovery (at most 16
        // files and 16 MiB total). Never decode arbitrary siblings here.
        let mut rejected = offer.rejected().clone();
        ensure!(
            canonical_path(offer.source.parent().context(CHANGED)?)? == self.folder,
            CHANGED
        );
        let (id, time) = generation(&offer.source, &offer.checkpoint).context(CHANGED)?;
        for (i, entry) in fs::read_dir(&self.folder)?.enumerate() {
            ensure!(
                alive.strong_count() != 0 && i < 32_768,
                "Review cancelled or folder too large"
            );
            let path = entry?.path();
            if let Some((owner, stamp)) = generation(&offer.source, &path)
                && owner == id
                && (stamp, path.file_name()) > (time, offer.checkpoint.file_name())
            {
                let (len, modified, hash) = rejected
                    .remove(path.file_name().context(CHANGED)?)
                    .context(CHANGED)?;
                let (mut file, meta) = regular(&path, len)?;
                ensure!(meta.len() == len && meta.modified()? == modified, CHANGED);
                let mut bytes = vec![0; len as usize];
                file.read_exact(&mut bytes)?;
                let after = file.metadata()?;
                ensure!(
                    after.len() == len
                        && after.modified()? == modified
                        && blake3::hash(&bytes) == hash,
                    CHANGED
                );
            }
        }
        ensure!(rejected.is_empty(), CHANGED);
        // Check the actual inputs last, after potentially slow enumeration.
        ensure!(
            alive.strong_count() != 0 && Self::capture(offer)? == *self,
            CHANGED
        );
        Ok(())
    }
}

pub(super) fn generation(source: &Path, checkpoint: &Path) -> Option<(ProjectId, u128)> {
    let stem = Path::new(checkpoint.file_stem()?);
    if checkpoint.extension()? != "rizz" || stem.file_stem()? != source.file_name()? {
        return None;
    }
    let mut fields = stem
        .extension()?
        .to_str()?
        .strip_prefix("rune_")?
        .split('_');
    let id = fields.next()?.parse().ok()?;
    let time = fields.next()?.parse().ok()?;
    fields.next()?.parse::<ProjectId>().ok()?;
    fields.next().is_none().then_some((id, time))
}

pub(in crate::welcome) enum Link {
    Verified,
    Missing,
    Changed,
    Unchecked,
}

fn local_path(folder: &Path, relative: &str) -> Option<PathBuf> {
    if relative.len() > 4096 || relative.contains(['\\', ':', '\0']) {
        return None;
    }
    let mut path = folder.to_owned();
    for (i, part) in relative.split('/').enumerate() {
        if i >= 32 || matches!(part, "" | "." | "..") || part.ends_with(['.', ' ']) {
            return None;
        }
        #[cfg(windows)]
        {
            let base = part.split('.').next()?.trim_end().to_ascii_uppercase();
            if matches!(
                base.as_str(),
                "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
            ) || base.starts_with("COM") && base.chars().count() == 4
                || base.starts_with("LPT") && base.chars().count() == 4
            {
                return None;
            }
        }
        path.push(part);
    }
    Some(path)
}

pub(in crate::welcome) fn audio(
    folder: &Path,
    relative: Option<&str>,
    expected: &str,
    budget: &mut u64,
    alive: &Weak<()>,
) -> Result<Link> {
    ensure!(alive.strong_count() != 0, "Review closed");
    let Some(path) = relative.and_then(|rel| local_path(folder, rel)) else {
        return Ok(Link::Unchecked);
    };
    // Check each component before touching the next. Canonicalizing an
    // untrusted complete path first could already contact a remote share.
    let mut current = folder.to_owned();
    for part in path.strip_prefix(folder)?.components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if plain(&meta) && (current == path || meta.is_dir()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Link::Missing),
            _ => return Ok(Link::Unchecked),
        }
    }
    let (mut file, meta) = regular(&path, (*budget).min(256 << 20))?;
    let len = meta.len();
    let mut remaining = len;
    let mut hash = blake3::Hasher::new();
    let mut buf = [0; 64 * 1024];
    while remaining > 0 {
        ensure!(alive.strong_count() != 0, "Review closed");
        let chunk = remaining.min(buf.len() as u64) as usize;
        *budget -= chunk as u64;
        file.read_exact(&mut buf[..chunk])?;
        hash.update(&buf[..chunk]);
        remaining -= chunk as u64;
    }
    ensure!(file.metadata()?.len() == len, CHANGED);
    Ok(if hash.finalize().to_hex().as_str() == expected {
        Link::Verified
    } else {
        Link::Changed
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn review_only_hashes_plain_local_members_within_budget() -> Result<()> {
        let dir = Scratch(std::env::temp_dir().join(format!("review-{}", ProjectId::new())));
        fs::create_dir(&dir.0)?;
        let folder = dir.0.join("song");
        fs::create_dir(&folder)?;
        let data = b"bounded reference";
        let digest = blake3::hash(data).to_string();
        fs::write(dir.0.join("outside"), data)?;
        fs::write(folder.join("inside"), data)?;
        let active = Arc::new(());
        let alive = Arc::downgrade(&active);
        let mut budget = data.len() as u64;
        for rel in [
            None,
            Some("../outside"),
            Some("/outside"),
            Some("C:/outside"),
            Some("\\\\server\\share"),
            Some("a/../../outside"),
        ] {
            assert!(matches!(
                audio(&folder, rel, &digest, &mut budget, &alive)?,
                Link::Unchecked
            ));
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&dir.0, folder.join("alias"))?;
            fs::hard_link(dir.0.join("outside"), folder.join("other"))?;
            for rel in ["alias/outside", "other"] {
                assert!(matches!(
                    audio(&folder, Some(rel), &digest, &mut budget, &alive)?,
                    Link::Unchecked
                ));
            }
        }
        assert!(matches!(
            audio(&folder, Some("inside"), &digest, &mut budget, &alive)?,
            Link::Verified
        ));
        assert_eq!(budget, 0);
        assert!(audio(&folder, Some("inside"), &digest, &mut budget, &alive).is_err());
        drop(active);
        budget = data.len() as u64;
        assert!(audio(&folder, Some("inside"), &digest, &mut budget, &alive).is_err());
        assert_eq!(budget, data.len() as u64);
        Ok(())
    }
}
