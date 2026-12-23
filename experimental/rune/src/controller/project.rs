use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use rizz_core::{BuiltinKind, DeviceKind, Document, ProjectId};
use rizz_media::{ImportOptions, MediaCache, import::VerifiedSnapshot};
use rizz_persist::paths::{MediaLocation, canonical_path, resolve_verified_media};
use rizz_persist::{Extensions, LoadedProject, ParamCodec, SaveOptions, save_atomic};

pub(super) struct Builtins;

impl ParamCodec for Builtins {
    fn models_number(&self, ty: &str, key: &str) -> bool {
        BuiltinKind::from_type_str(ty)
            .is_some_and(|kind| rizz_dsp::builtin_params(kind).iter().any(|p| p.key == key))
    }

    fn choices(&self, ty: &str, key: &str) -> Option<&'static [&'static str]> {
        let desc = rizz_dsp::builtin_params(BuiltinKind::from_type_str(ty)?)
            .iter()
            .find(|p| p.key == key)?;
        desc.is_discrete().then_some(desc.choices)
    }
}

#[cfg(test)]
pub(super) fn load(source: &Path) -> Result<LoadedProject> {
    Ok(read_session(source, false)?.0)
}

pub(super) fn read_preserving(source: &Path) -> Result<LoadedProject> {
    Ok(read_session(source, true)?.0)
}

pub(super) fn read_session(
    source: &Path,
    allow_offline: bool,
) -> Result<(LoadedProject, Option<String>)> {
    let (loaded, digest, _) = read_generation(source, allow_offline, None)?;
    Ok((loaded, digest))
}

/// The review may precede an unsaved-work prompt. Authenticate the actual
/// input buffer before decoding either a session or a repair candidate.
pub(super) fn read_generation(
    source: &Path,
    allow_offline: bool,
    reviewed: Option<blake3::Hash>,
) -> Result<(LoadedProject, Option<String>, blake3::Hash)> {
    let codec = Builtins;
    let processors = rizz_engine::DspProcessorFactory::new();
    let forge = rizzdaw_cli::forge::ProjectForge::new(source, &codec, &processors);
    // The path may already name a different file by the time audio starts.
    // Only the buffer actually decoded can identify the opened generation.
    let bytes = fs::read(source).with_context(|| format!("reading {}", source.display()))?;
    let generation = blake3::hash(&bytes);
    ensure!(
        reviewed.is_none_or(|expected| expected == generation),
        "Project changed since review. Review the file again before opening."
    );
    let mut loaded = rizz_persist::project::decode_any(&bytes, &forge)
        .with_context(|| format!("opening {}", source.display()))?;
    ensure!(!loaded.read_only, "{}", rizz_persist::READ_ONLY_BANNER);
    super::forge::check_live_patches(&loaded.document)?;
    if !allow_offline {
        reject_plugins(&loaded.document)?;
    }
    {
        let mut fallback_range = rizz_engine::freeze::fallback_range_warning(&loaded.document);
        loaded.warnings.retain(|warning| {
            !matches!(warning, rizz_persist::LoadWarning::Validation(issue) if fallback_range(issue))
        });
    }
    let digest = (rizz_persist::container::has_magic(&bytes)
        && loaded.source_schema_version == rizz_persist::SCHEMA_VERSION)
        .then(|| generation.to_string());
    Ok((loaded, digest, generation))
}

fn reject_plugins(doc: &Document) -> Result<()> {
    for device in doc
        .tracks()
        .iter()
        .flat_map(|t| t.devices())
        .chain(doc.master().devices())
    {
        if let DeviceKind::Clap { plugin_name, .. } = device.kind() {
            bail!(
                "External plugins are unsupported: {plugin_name} ({})",
                device.id()
            );
        }
    }
    Ok(())
}

// Serial imports: reserve all resident planes up front, then reuse the remaining
// space for each verified file and (after decode) temporary resampling planes.
pub(super) fn snapshot_limit(doc: &Document, rate: u32) -> Result<u64> {
    const LIMIT: &str = "Resident audio exceeds the 512 MiB project budget";
    const SCRATCH: u64 = 8 << 20;
    let mut free = (512u64 << 20) - SCRATCH;
    let mut workspace = 0;
    for media in doc.media().values() {
        let native = media.length_frames();
        let from = u64::from(media.native_rate());
        let to = u64::from(rate);
        // Bound fixed-input resampler chunk sizes even for tiny files.
        ensure!(
            from > 0 && to > 0 && to <= 96 * from,
            "Unsupported media rate conversion: {from} to {to} Hz"
        );
        let extra = if from == to {
            0 // the engine cache shares the native Arc
        } else {
            native.checked_mul(to).context(LIMIT)?.div_ceil(from)
        };
        let bytes = native
            .checked_add(extra)
            .and_then(|frames| frames.checked_mul(4 * u64::from(media.channels())))
            .context(LIMIT)?;
        free = free.checked_sub(bytes).context(LIMIT)?;
        if from != to {
            // Planar native copy and output buffer during conversion to boxes.
            workspace = workspace.max(bytes);
        }
    }
    ensure!(free >= workspace, LIMIT);
    Ok(free.min(256 << 20))
}

/// Adding resident PCM can lower the space left for each encoded snapshot.
/// Check existing files before committing an edit that could preclude reopen.
pub(super) fn admission(doc: &Document, rate: u32, source: &Path) -> Result<u64> {
    let limit = snapshot_limit(doc, rate)?;
    super::drums::check_sources(doc, source, None, limit)?;
    Ok(limit)
}

pub(super) fn decode(
    doc: &Document,
    source: &Path,
    rate: u32,
    warnings: &mut Vec<String>,
) -> Result<Arc<MediaCache>> {
    let limit = snapshot_limit(doc, rate)?;
    let cache = Arc::new(MediaCache::new());
    for media in doc.media().values() {
        let path = match resolve_verified_media(media, Some(source))? {
            MediaLocation::Relative(p) | MediaLocation::Absolute(p) => p,
            MediaLocation::Missing => bail!("Missing media: {}", media.path_absolute()),
        };
        let options = ImportOptions {
            media_id: Some(media.id()),
            engine_rate: Some(rate),
            cache: Some(cache.clone()),
            ..Default::default()
        };
        let decoded = VerifiedSnapshot::capture(&path, media, limit)?
            .import(options)
            .with_context(|| format!("decoding {}", path.display()))?;
        ensure!(
            &decoded.content_hash == media.content_hash(),
            "Media changed: {}",
            path.display()
        );
        warnings.extend(decoded.warnings.iter().map(ToString::to_string));
    }
    Ok(cache)
}

pub(super) fn publish(
    source: &Path,
    target: &Path,
    doc: &Document,
    extensions: &Extensions,
) -> Result<PathBuf> {
    publish_generation(source, target, doc, extensions).map(|(path, _)| path)
}

pub(super) fn publish_generation(
    source: &Path,
    target: &Path,
    doc: &Document,
    extensions: &Extensions,
) -> Result<(PathBuf, String)> {
    let target = std::path::absolute(target)?;
    let canonical = canonical_path(source.parent().context("source has no directory")?)?;
    let dir = canonical.as_path();
    ensure!(
        canonical_path(target.parent().context("missing project directory")?)? == dir
            && target.file_name() != source.file_name(),
        "choose a new sibling file"
    );
    let target = dir.join(target.file_name().context("missing project filename")?);
    // Only recovery::identity may publish a checkpoint, after digesting the
    // stage. A normal Save As here could impersonate a legacy take, or mark
    // the session clean with a mismatched token that Open would reject.
    ensure!(
        !super::recovery::reserved_checkpoint(&target),
        "Choose a project filename outside the reserved checkpoint names"
    );
    ensure!(
        target
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rizz")),
        "expected .rizz"
    );
    // save_atomic replaces its target. Give it a fresh private directory;
    // only the final publication exposes the requested name (atomic create-new,
    // even for concurrent writers, aliases, or dangling destination links).
    let stage = dir.join(format!(".rune-{}", ProjectId::new()));
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let stage = rizz_persist::publish::ProjectStage::create(&stage)
        .context("creating pinned copy staging directory")?;
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let file = stage.file();
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let file = {
        fs::create_dir(&stage).context("creating copy staging directory")?;
        stage.join("verified.rizz")
    };
    let mut pin = None;
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let mut moved = false;
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let moved = false;
    let result = (|| -> Result<String> {
        // Only a durable snapshot needs its generated siblings. Ordinary
        // admission checks (import, print, new MIDI) must stay read-only.
        super::drums::pending(doc)?.publish()?;
        let codec = Builtins;
        let processors = rizz_engine::DspProcessorFactory::new();
        let forge = rizzdaw_cli::forge::ProjectForge::new(source, &codec, &processors);
        save_atomic(&file, doc, extensions, &forge, &SaveOptions::default())?;
        let verified = pin.insert(fs::File::open(&file)?);
        let digest = rizz_persist::paths::hash_file(&file)?;
        super::generated::Scratch::verify_file(verified, &file)?;
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            moved = stage
                .publish(
                    verified,
                    target.file_name().context("missing project filename")?,
                )
                .with_context(|| format!("publishing {}", target.display()))?
                == rizz_persist::publish::Publication::Moved;
        }
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        fs::hard_link(&file, &target)
            .with_context(|| format!("publishing {}", target.display()))?;
        super::generated::Scratch::verify_file(verified, &target)?;
        Ok(digest)
    })();
    if !moved
        && pin
            .as_ref()
            .is_some_and(|p| super::generated::Scratch::verify_file(p, &file).is_ok())
    {
        let _ = fs::remove_file(file);
    }
    drop(pin);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    stage.remove_empty();
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let _ = fs::remove_dir(stage);
    let digest = result?;
    #[cfg(unix)]
    let _ = fs::File::open(dir).and_then(|f| f.sync_all());
    Ok((target, digest))
}
