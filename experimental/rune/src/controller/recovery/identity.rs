//! Keep the existing suffix length and grammar. Legacy checkpoints use a
//! random v4 UUID; v8 carries a checksum of the captured generation. This
//! detects substitutions and accidental renames, not an authenticated writer.
use super::{checkpoint_parts, generation, project, tagged_path};
use crate::controller::generated::Scratch;
use anyhow::{Context, Result, ensure};
use rizz_core::{Document, ProjectId};
use rizz_persist::{Extensions, paths::hash_file};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

fn tag(owner: &Path, time: u128, digest: &str) -> ProjectId {
    let mut hash = blake3::Hasher::new();
    hash.update(&time.to_le_bytes());
    hash.update(digest.as_bytes());
    hash.update(owner.file_name().unwrap_or_default().as_encoded_bytes());
    let mut bytes = [0; 16];
    hash.finalize_xof().fill(&mut bytes);
    // RFC 9562 custom UUID. Only the filename token, never a project ID.
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    ProjectId::from_uuid(uuid::Uuid::from_bytes(bytes))
}

/// `digest` must come from the exact bytes decoded by project::read_session.
pub(in crate::controller) fn verify(
    path: &Path,
    id: ProjectId,
    digest: Option<&str>,
) -> Result<()> {
    let Some((owner, expected, time, token)) = checkpoint_parts(path) else {
        return Ok(());
    };
    ensure!(
        id == expected
            && match token.as_uuid().get_version_num() {
                4 => true,
                8 => digest.is_some_and(|d| tag(&owner, time, d) == token),
                _ => false,
            },
        "Checkpoint identity changed; check the original and earlier snapshots before continuing"
    );
    Ok(())
}

pub(super) fn publish(
    source: &Path,
    time: u128,
    doc: &Document,
    extensions: &Extensions,
) -> Result<PathBuf> {
    let id = doc.meta().id;
    let owner = generation(source, id).map_or_else(|| source.to_owned(), |(base, _)| base);
    // Only expose a discoverable filename after the verified container has
    // a digest. Never replace another session's checkpoint, even on a tie.
    let stage = source.with_file_name(format!(".rune-recovery-{}.rizz", ProjectId::new()));
    let (stage, digest) = project::publish_generation(source, &stage, doc, extensions)?;
    let target = tagged_path(source, id, time, tag(&owner, time, &digest));
    let target = stage.with_file_name(target.file_name().context("Missing checkpoint name")?);
    let pin = File::open(&stage)?;
    Scratch::verify_file(&pin, &stage)?;
    ensure!(hash_file(&stage)? == digest, "Checkpoint stage changed");
    let publication = rizz_persist::publish::publish_new(&stage, &target)
        .context("Publishing recovery checkpoint")?;
    Scratch::verify_file(&pin, &target)?;
    ensure!(
        hash_file(&target)? == digest,
        "Published checkpoint changed"
    );
    // An interrupted or contested stage is safer left intact. In particular,
    // never clean up a replacement or use a public generation as scratch.
    if publication == rizz_persist::publish::Publication::Linked
        && Scratch::verify_file(&pin, &stage).is_ok()
    {
        let _ = fs::remove_file(stage);
    }
    #[cfg(unix)]
    File::open(target.parent().context("Missing checkpoint directory")?)?.sync_all()?;
    Ok(target)
}
