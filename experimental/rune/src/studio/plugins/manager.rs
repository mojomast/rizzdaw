//! Read-only projections of the controller cache. No filesystem checks during paint.
use rizz_core::plugin_api::PluginDescriptor;
use rizz_plugin::{EntryStatus, ScanCache};
use std::collections::HashMap;

pub(super) struct Row<'a> {
    pub title: String,
    pub detail: String,
    pub path: String,
    pub plugin: Option<&'a PluginDescriptor>,
    pub failure: Option<&'a rizz_plugin::FileKey>,
}

fn catalog(cache: &ScanCache) -> impl Iterator<Item = (&PluginDescriptor, bool)> {
    // Count across all classes before filtering: even a hidden duplicate blocks a grant.
    let mut counts = HashMap::new();
    for d in cache.plugins() {
        *counts.entry(&d.id).or_insert(0usize) += 1;
    }
    cache
        .plugins()
        .map(move |d| (d, counts.get(&d.id) == Some(&1)))
}

pub(super) fn results<'a>(cache: &'a ScanCache, query: &str) -> Vec<Row<'a>> {
    let query = query.to_lowercase();
    let plugins = catalog(cache).map(|(d, unique)| {
        let format = if d.id.starts_with("vst3:") {
            "VST3"
        } else {
            "CLAP"
        };
        let role = if d.is_instrument {
            "Instrument"
        } else {
            "Effect"
        };
        let status = if !unique {
            "Duplicate ID"
        } else if d.is_supported() {
            "Scanned"
        } else {
            "Unsupported"
        };
        Row {
            title: d.name.clone(),
            detail: format!("{format} · {role} · {status} · {}", d.vendor),
            path: d.path.display().to_string(),
            plugin: unique.then_some(d),
            failure: None,
        }
    });
    let failed = cache.failed().filter_map(|entry| {
        let EntryStatus::Failed { reason, .. } = &entry.status else {
            return None;
        };
        let path = &entry.key.path;
        Some(Row {
            title: format!(
                "Failed · {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            detail: reason.clone(),
            path: path.display().to_string(),
            plugin: None,
            failure: Some(&entry.key),
        })
    });
    plugins
        .chain(failed)
        .filter(|row| {
            if query.trim().is_empty() {
                return true;
            }
            let text = format!("{} {} {}", row.title, row.detail, row.path).to_lowercase();
            query.split_whitespace().all(|term| text.contains(term))
        })
        .collect()
}

#[cfg(any(feature = "workspace-experimental", test))]
pub(crate) fn effects(cache: &ScanCache) -> impl Iterator<Item = &PluginDescriptor> {
    catalog(cache).filter_map(|(d, unique)| {
        (unique && d.is_effect && !d.is_instrument && d.is_supported()).then_some(d)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::plugin_api::{AudioPortLayout, PluginFormatId};
    use rizz_plugin::{CacheEntry, FileKey};

    fn fixture() -> ScanCache {
        let mut cache = ScanCache::default();
        let key = FileKey {
            path: "trusted/Room.clap".into(),
            size: 8,
            mtime_ns: 1,
        };
        let effect = PluginDescriptor {
            format: PluginFormatId::Clap,
            id: "example.room".into(),
            name: "Echo".into(),
            vendor: "Studio".into(),
            version: String::new(),
            path: key.path.clone(),
            features: vec![],
            is_instrument: false,
            is_effect: true,
            audio_ports: Some(AudioPortLayout {
                inputs: vec![2],
                outputs: vec![2],
            }),
        };
        let mut instrument = effect.clone();
        instrument.id = "example.keys".into();
        instrument.is_instrument = true;
        let mut unknown = effect.clone();
        unknown.id = "example.unknown".into();
        unknown.audio_ports = None;
        cache.entries.push(CacheEntry {
            key,
            status: EntryStatus::Ok {
                plugins: vec![effect, instrument, unknown],
            },
        });
        cache.entries.push(CacheEntry {
            key: FileKey {
                path: "trusted/broken.vst3".into(),
                size: 1,
                mtime_ns: 2,
            },
            status: EntryStatus::Failed {
                reason: "Timeout".into(),
                retry: false,
            },
        });
        cache
    }

    #[test]
    fn cancelled_folder_never_enters_rescan_scope() -> anyhow::Result<()> {
        use super::super::{Request, finish_roots, prepare};
        let mut roots = vec![std::path::PathBuf::from("trusted")];
        let cache = fixture();
        let mut location = 0;
        for cancelled in [true, false] {
            let (paths, _) = prepare(&roots, &cache, &Request::Add("second".into()))?;
            let mut pending = Some(paths);
            finish_roots(&mut roots, &mut location, &mut pending, cancelled);
            assert!(pending.is_none());
            let (scope, _) = prepare(&roots, &cache, &Request::Rescan)?;
            assert_eq!(scope.contains(&"second".into()), !cancelled);
            assert_eq!(location, usize::from(!cancelled));
        }
        Ok(())
    }

    #[test]
    fn rescan_reuses_locations_without_releasing_failures() -> anyhow::Result<()> {
        use super::super::{Request, prepare};
        let cache = fixture();
        assert!(prepare(&[], &cache, &Request::Rescan).is_err());
        let roots = ["trusted".into(), "other".into()];
        let (paths, snapshot) = prepare(&roots, &cache, &Request::Rescan)?;
        assert_eq!(paths, roots);
        assert!(matches!(
            snapshot.entries[1].status,
            EntryStatus::Failed { retry: false, .. }
        ));
        let (paths, _) = prepare(&roots, &cache, &Request::Add("trusted".into()))?;
        assert_eq!(paths, roots);
        Ok(())
    }

    #[test]
    fn retry_is_scoped_and_cancellation_does_not_arm_next_scan() -> anyhow::Result<()> {
        use super::super::{Request, merge_retry, prepare};
        let mut cache = fixture();
        let mut other = cache.entries[1].clone();
        other.key.path = "trusted/other.clap".into();
        cache.upsert(other);
        let key = results(&cache, "broken")[0]
            .failure
            .expect("failure key")
            .clone();
        let request = Request::Retry(key.clone());
        let roots = ["trusted".into()];
        assert!(prepare(&["other".into()], &cache, &request).is_err());
        let (paths, mut snapshot) = prepare(&roots, &cache, &request)?;
        assert_eq!(paths, [key.path.clone()]);
        snapshot.retain_paths(&paths);
        assert!(matches!(
            snapshot.entries[0].status,
            EntryStatus::Failed { retry: true, .. }
        ));
        assert!(merge_retry(&cache, &key, snapshot.clone()).is_none());
        snapshot.entries[0].status = EntryStatus::Ok { plugins: vec![] };
        let mut changed = snapshot.clone();
        changed.entries[0].key.mtime_ns += 1;
        assert!(merge_retry(&cache, &key, changed).is_none());
        let merged = merge_retry(&cache, &key, snapshot).expect("completed retry");
        assert_eq!(merged.plugins().count(), cache.plugins().count());
        assert_eq!(merged.failed().count(), 1);
        assert!(matches!(
            merged.entries[2].status,
            EntryStatus::Failed { retry: false, .. }
        ));
        assert!(prepare(&roots, &merged, &request).is_err());
        cache.entries[1].key.mtime_ns += 1;
        assert!(prepare(&roots, &cache, &request).is_err());
        Ok(())
    }

    #[test]
    fn replaced_module_cannot_reuse_a_painted_insert() {
        let mut cache = fixture();
        let key = cache.entries[0].key.clone();
        assert!(super::super::same_scan(&cache, Some(&key), "example.room").is_ok());
        cache.entries[0].key.mtime_ns += 1;
        assert!(super::super::same_scan(&cache, Some(&key), "example.room").is_err());
    }

    #[test]
    fn search_across_fields_keeps_failures_read_only() {
        let cache = fixture();
        assert_eq!(
            results(&cache, " echo STUDIO room CLAP effect scanned ").len(),
            1
        );
        let failed = results(&cache, "failed vst3 timeout");
        assert_eq!(failed.len(), 1);
        assert!(failed[0].plugin.is_none());
        assert!(results(&cache, "missing").is_empty());
    }

    #[test]
    fn picker_excludes_unknown_layouts_instruments_and_cross_role_duplicates() {
        let mut cache = fixture();
        assert_eq!(
            effects(&cache).map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["example.room"]
        );
        let EntryStatus::Ok { plugins } = &mut cache.entries[0].status else {
            unreachable!()
        };
        plugins[1].id = "example.room".into();
        assert!(effects(&cache).next().is_none());
        assert!(results(&cache, "duplicate effect")[0].plugin.is_none());
    }
}
