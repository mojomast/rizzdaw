//! Machine-local named layouts. Stage the complete candidate before publishing;
//! a corrupt file can never turn into an empty, writable library by accident.
use super::{Pending, Saved, read_bounded};
use crate::workspace::compose::presets::{self, FACTORY};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

const FILE: &str = "workspace-layouts-v1.json";
const LOCK: &str = "workspace-layouts.lock";
const LIMIT: u64 = 512 * 1024;
const MAX_CUSTOM: usize = 32;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entries {
    version: u32,
    // Preserve duplicates during decoding so registration can reject them.
    custom: Vec<(String, Saved)>,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid layout or duplicate name",
    )
}

impl Entries {
    // Producer was a valid personal name before the factory recipe shipped.
    // Keep that layout addressable until its owner renames or deletes it.
    fn factories(&self) -> impl Iterator<Item = presets::Recipe> + '_ {
        let personal = self.custom.iter().any(|(n, _)| n == presets::PRODUCER);
        FACTORY
            .into_iter()
            .filter(move |r| !personal || r.name != presets::PRODUCER)
    }

    fn check(&self) -> io::Result<()> {
        if self.version != 1 || self.custom.len() > MAX_CUSTOM {
            return Err(invalid());
        }
        let mut names = presets::registry(self.factories()).ok_or_else(invalid)?;
        for (name, saved) in &self.custom {
            if saved.version != 2 || saved.mixer_devices_ratio.is_some() {
                return Err(invalid());
            }
            saved
                .staged()
                .ok_or_else(invalid)?
                .register(&mut names, name)
                .map_err(|_| invalid())?;
        }
        Ok(())
    }
}

pub(crate) struct Library {
    entries: Entries,
    original: Option<Vec<u8>>,
}

fn read(dir: &Path) -> io::Result<Option<Vec<u8>>> {
    match read_bounded(&dir.join(FILE), LIMIT) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Library {
    pub(super) fn ensure_current(&self, dir: &Path) -> io::Result<()> {
        if read(dir)? != self.original {
            return Err(io::Error::other("Layouts changed · refresh the list"));
        }
        Ok(())
    }

    pub(crate) fn load(dir: &Path) -> io::Result<Self> {
        let original = read(dir)?;
        let entries = match original.as_deref() {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => Entries {
                version: 1,
                custom: vec![],
            },
        };
        entries.check()?;
        Ok(Self { entries, original })
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.custom.iter().map(|(name, _)| name.as_str())
    }

    pub(super) fn factory_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.entries.factories().map(|r| r.name)
    }

    fn change(
        &mut self,
        dir: &Path,
        edit: impl FnOnce(&mut Vec<(String, Saved)>) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut candidate = self.entries.clone();
        edit(&mut candidate.custom)?;
        if candidate
            .custom
            .iter()
            .any(|(name, _)| self.factory_names().any(|n| n == name))
        {
            return Err(invalid());
        }
        candidate.check()?;
        let bytes = serde_json::to_vec(&candidate)?;
        let pending = Pending::stage(dir, FILE, &bytes, LIMIT)?;
        // The OS releases the lock on process exit. The file is a stable
        // rendezvous, not a lease: never truncate, unlink or age it out.
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(LOCK))?;
        lock.try_lock().map_err(|err| match err {
            fs::TryLockError::WouldBlock => {
                io::Error::new(io::ErrorKind::WouldBlock, "Layouts are busy · retry")
            }
            fs::TryLockError::Error(error) => error,
        })?;
        self.ensure_current(dir)?;
        pending.publish()?;
        self.entries = candidate;
        self.original = Some(bytes);
        Ok(())
    }

    pub(super) fn create(&mut self, dir: &Path, name: String, mut saved: Saved) -> io::Result<()> {
        // Named Compose layouts never silently spawn or close native windows.
        saved.mixer_devices_ratio = None;
        saved.mixer_devices_arrangement = None;
        self.change(dir, |v| {
            v.push((name, saved));
            Ok(())
        })
    }

    pub(crate) fn rename(&mut self, dir: &Path, old: &str, new: String) -> io::Result<()> {
        self.change(dir, |v| {
            v.iter_mut().find(|(n, _)| n == old).ok_or_else(invalid)?.0 = new;
            Ok(())
        })
    }

    pub(crate) fn delete(&mut self, dir: &Path, name: &str) -> io::Result<()> {
        self.change(dir, |v| {
            let index = v.iter().position(|(n, _)| n == name).ok_or_else(invalid)?;
            v.remove(index);
            Ok(())
        })
    }

    pub(super) fn resolve(&self, name: &str) -> Option<(Saved, bool)> {
        if let Some(recipe) = self.entries.factories().find(|r| r.name == name) {
            let host = recipe.build()?;
            return Some((
                Saved {
                    version: 2,
                    left: host.left().key().into(),
                    ratio_bp: host.ratio_bp(),
                    layout: Some(host.encode()?),
                    height: recipe.height,
                    browser: recipe.browser,
                    browser_width: 300.,
                    mixer_devices_ratio: None,
                    mixer_devices_arrangement: None,
                },
                recipe.mixer_window,
            ));
        }
        self.entries
            .custom
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, layout)| (layout.clone(), false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn producer_is_opt_in_and_preserves_an_older_personal_namesake() -> anyhow::Result<()> {
        let tmp = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let dir = tmp.path();
        let mut lib = Library::load(dir)?;
        let (compose, mixer) = lib.resolve("Compose").unwrap();
        assert!(!compose.browser && !mixer);
        assert!(lib.create(dir, "Producer".into(), compose.clone()).is_err());
        let legacy = Entries {
            version: 1,
            custom: vec![("Producer".into(), compose)],
        };
        let bytes = serde_json::to_vec(&legacy)?;
        fs::write(dir.join(FILE), &bytes)?;
        let mut lib = Library::load(dir)?;
        assert!(!lib.factory_names().any(|n| n == "Producer"));
        let (personal, mixer) = lib.resolve("Producer").unwrap();
        assert!(!personal.browser && !mixer);
        assert_eq!(fs::read(dir.join(FILE))?, bytes);
        lib.rename(dir, "Producer", "Keys".into())?;
        assert!(lib.factory_names().any(|n| n == "Producer"));
        let (producer, mixer) = lib.resolve("Producer").unwrap();
        assert!(producer.browser && mixer);
        assert!(
            producer
                .staged()
                .unwrap()
                .mounted(crate::workspace::Panel::Drums)
        );
        assert!(!lib.resolve("Keys").unwrap().1);
        Ok(())
    }

    #[test]
    fn interrupted_and_short_stages_never_replace_the_last_accepted_library() -> anyhow::Result<()>
    {
        let tmp = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let dir = tmp.path();
        let mut lib = Library::load(dir)?;
        let (sound, _) = lib.resolve("Sound Design").unwrap();
        lib.create(dir, "Keys".into(), sound)?;
        let original = fs::read(dir.join(FILE))?;
        let mut next = lib.entries.clone();
        next.custom[0].0 = "Uncommitted".into();
        let bytes = serde_json::to_vec(&next)?;
        let stage = Pending::stage(dir, FILE, &bytes, LIMIT)?;
        let temp = stage.temp.clone();
        fs::write(&temp, &bytes[..bytes.len() / 2])?;
        assert!(stage.publish().is_err());
        assert!(!temp.exists());
        let orphan = dir.join(format!("{FILE}.{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&orphan, &bytes)?;
        let mut fresh = Library::load(dir)?;
        assert_eq!(fresh.names().collect::<Vec<_>>(), ["Keys"]);
        assert_eq!(fs::read(dir.join(FILE))?, original);
        fresh.rename(dir, "Keys", "Live".into())?;
        assert_eq!(fs::read(orphan)?, bytes);
        assert!(lib.ensure_current(dir).is_err());
        assert!(Library::load(dir)?.resolve("Live").is_some());
        Ok(())
    }

    #[test]
    fn live_lock_refuses_then_same_picker_retries_with_leftover_lock_file() -> anyhow::Result<()> {
        let tmp = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let dir = tmp.path();
        let mut lib = Library::load(dir)?;
        let (layout, _) = lib.resolve("Compose").unwrap();
        lib.create(dir, "Before".into(), layout)?;
        let before = read(dir)?;
        fs::write(dir.join(LOCK), b"old owner")?;
        let other = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join(LOCK))?;
        other.try_lock()?;
        assert_eq!(
            lib.rename(dir, "Before", "After".into())
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(read(dir)?, before);
        assert!(lib.resolve("Before").is_some());
        drop(other);
        lib.rename(dir, "Before", "After".into())?;
        assert!(Library::load(dir)?.resolve("After").is_some());
        assert_eq!(fs::read(dir.join(LOCK))?, b"old owner");
        Ok(())
    }

    #[test]
    fn stale_writers_and_invalid_names_never_replace_a_saved_layout() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("layouts-{}", uuid::Uuid::new_v4()));
        let mut a = Library::load(&dir)?;
        let mut b = Library::load(&dir)?;
        let (sound, _) = a.resolve("Sound Design").unwrap();
        a.create(&dir, "Keys".into(), sound.clone())?;
        let before = read(&dir)?;
        assert!(b.create(&dir, "Old".into(), sound.clone()).is_err());
        assert!(a.rename(&dir, "Keys", "Compose".into()).is_err());
        assert!(a.create(&dir, "Keys".into(), sound).is_err());
        assert!(a.delete(&dir, "Drums").is_err());
        assert_eq!(read(&dir)?, before);
        a.rename(&dir, "Keys", "Pad".into())?;
        let mut reopened = Library::load(&dir)?;
        let (saved, float) = reopened.resolve("Pad").unwrap();
        assert!(
            !float
                && saved
                    .staged()
                    .unwrap()
                    .mounted(crate::workspace::Panel::Precision)
        );
        reopened.delete(&dir, "Pad")?;
        assert_eq!(Library::load(&dir)?.names().count(), 0);
        assert!(!dir.join(super::super::FILE).exists());
        fs::write(dir.join(FILE), b"{broken")?;
        assert!(Library::load(&dir).is_err());
        assert_eq!(fs::read(dir.join(FILE))?, b"{broken");
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
