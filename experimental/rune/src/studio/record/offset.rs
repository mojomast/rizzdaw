//! User-local future-take recording offset preference. This is deliberately
//! separate from the `.rizz` project document: saving a project never writes
//! or embeds the capture offset, and reloading the preference never edits a
//! project, take or WAV file.
use rizzdaw_rune::controller::record::MAX_OFFSET_MS;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const OFFSET: &str = "recording-offset.txt";

/// Read and clamp the remembered offset. Missing, unreadable or malformed
/// preferences fall back to 0 (the capture default), matching Classic load.
pub(super) fn load(dir: &Path) -> i32 {
    let path = dir.join(OFFSET);
    if !dir.is_absolute()
        || !fs::symlink_metadata(&path)
            .ok()
            .is_some_and(|meta| meta.is_file())
    {
        return 0;
    }
    let mut value = String::new();
    let read = fs::File::open(&path)
        .ok()
        .and_then(|file| file.take(32).read_to_string(&mut value).ok());
    if read.is_none() {
        return 0;
    }
    value.trim().parse::<i32>().map_or(0, |offset_ms| {
        offset_ms.clamp(-MAX_OFFSET_MS, MAX_OFFSET_MS)
    })
}

/// Atomically persist a validated replacement offset. A failure leaves any
/// previous preference file intact and never touches the in-memory settings
/// because the caller commits them only after this returns `Ok`.
#[cfg_attr(not(feature = "workspace-experimental"), allow(dead_code))]
pub(super) fn save(dir: &Path, offset_ms: i32) -> Result<(), String> {
    if !(-MAX_OFFSET_MS..=MAX_OFFSET_MS).contains(&offset_ms) {
        return Err("Recording offset must be within ±1000 ms".into());
    }
    if !dir.is_absolute() {
        return Err("User data directory unavailable".into());
    }
    fs::create_dir_all(dir)
        .map_err(|error| format!("Could not create preference folder: {error}"))?;
    let path = dir.join(OFFSET);
    let tmp = dir.join(format!("{OFFSET}.{}.tmp", rizz_core::ProjectId::new()));
    let mut file = fs::File::create_new(&tmp)
        .map_err(|error| format!("Could not save recording offset: {error}"))?;
    let result = writeln!(file, "{offset_ms}").and_then(|()| file.sync_all());
    drop(file);
    result
        .and_then(|()| fs::rename(&tmp, &path))
        .map_err(|error| {
            let _ = fs::remove_file(&tmp);
            format!("Could not save recording offset: {error}")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn offset_preference_round_trips_clamps_and_refuses_invalid_writes() -> io::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let profile = dir.path().join("profile");
        assert_eq!(load(&profile), 0);
        for offset_ms in [-13, 0, 10, MAX_OFFSET_MS, -MAX_OFFSET_MS] {
            save(&profile, offset_ms).map_err(io::Error::other)?;
            assert_eq!(load(&profile), offset_ms);
        }
        assert!(save(&profile, MAX_OFFSET_MS + 1).is_err());
        assert!(save(Path::new("relative"), 5).is_err());

        fs::write(profile.join(OFFSET), "too many tokens")?;
        assert_eq!(load(&profile), 0);
        fs::write(profile.join(OFFSET), "1001")?;
        assert_eq!(load(&profile), MAX_OFFSET_MS);
        fs::write(profile.join(OFFSET), "-1001")?;
        assert_eq!(load(&profile), -MAX_OFFSET_MS);

        // A failed save leaves a non-directory path untouched.
        let blocked = dir.path().join("not-a-directory");
        fs::write(&blocked, "untouched")?;
        assert!(save(&blocked, 5).is_err());
        assert_eq!(fs::read_to_string(&blocked)?, "untouched");
        Ok(())
    }
}
