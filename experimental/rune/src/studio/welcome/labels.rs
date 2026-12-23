//! Display only. Paths and reviewed identities always come from the original row.
use std::{path::Path, time::SystemTime};

fn generated(stem: &str) -> Option<String> {
    let (prefix, token) = stem.rsplit_once(' ')?;
    let id = uuid::Uuid::parse_str(token).ok()?;
    if id.get_version_num() != 4 || id.to_string() != token {
        return None;
    }
    let kind = match prefix {
        "Rune Relinked" => "Relinked copy",
        "Rune Copy" => "Project copy",
        "Rune Backup" => "Previous save",
        _ => {
            let (label, stamp) = prefix.strip_prefix("Rune Backup ")?.rsplit_once(' ')?;
            let (label, family) = label.strip_suffix(']')?.rsplit_once(" [")?;
            if family.len() != 12 || !family.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let time = rizz_persist::autosave::parse_utc_compact(stamp)?;
            return Some(format!("{label} · Backup {}", utc(time)));
        }
    };
    // Copies with the same embedded title can live in the very same folder.
    // Keep a short file hint; never use it for comparison or opening.
    Some(format!("{kind} · {}", &token[..6]))
}

/// Keep ordinary Save As filenames first, even after an inherited title loads.
pub(super) fn project(path: &Path, title: Option<&str>) -> (String, Option<String>) {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let title = title
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != stem.as_ref() && generated(t).is_none());
    if let Some(kind) = file.strip_suffix(".rizz").and_then(generated) {
        return (
            title.map_or_else(|| kind.clone(), |t| format!("{t} · {kind}")),
            None,
        );
    }
    (file.into_owned(), title.map(str::to_owned))
}

/// Show enough of the parent to distinguish matching names in separate trees,
/// including two identical last folders. Full paths remain in the row help.
pub(super) fn folder<'a>(path: &Path, peers: impl Iterator<Item = &'a Path>) -> Option<String> {
    let dir = path.parent()?;
    let shared = peers
        .filter(|p| p.file_name() == path.file_name() && *p != path)
        .filter_map(Path::parent)
        .map(|other| {
            dir.components()
                .rev()
                .zip(other.components().rev())
                .take_while(|(a, b)| a == b)
                .count()
        })
        .max()?;
    let hint = dir
        .ancestors()
        .nth(shared + 1)
        .and_then(|base| dir.strip_prefix(base).ok())
        .unwrap_or(dir);
    Some(super::elide_middle(&hint.to_string_lossy(), 28))
}

pub(super) fn utc(time: SystemTime) -> String {
    if time < SystemTime::UNIX_EPOCH {
        return "before 1970".into();
    }
    let stamp = rizz_persist::autosave::format_utc_compact(time);
    if stamp.len() != 19 {
        return "date unavailable".into();
    }
    format!(
        "{}-{}-{} {}:{}:{}.{} UTC",
        &stamp[..4],
        &stamp[4..6],
        &stamp[6..8],
        &stamp[9..11],
        &stamp[11..13],
        &stamp[13..15],
        &stamp[15..18]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_use_titles_without_confusing_siblings_or_user_names() {
        let a = Path::new("Rune Relinked 12345678-1234-4000-8000-123456789012.rizz");
        let b = Path::new("Rune Relinked 98765432-1234-4000-8000-123456789012.rizz");
        let (name, _) = project(a, Some("夜"));
        assert!(name.starts_with("夜 · Relinked copy") && !name.contains("-4000-"));
        assert_ne!(name, project(b, Some("夜")).0);
        assert_eq!(
            project(Path::new("Rune Relinked Chorus.rizz"), Some("夜")),
            ("Rune Relinked Chorus.rizz".into(), Some("夜".into()))
        );
        let backup = Path::new(
            "Rune Backup Mix [abcdef123456] 20260102T031415000Z 12345678-1234-4000-8000-123456789012.rizz",
        );
        assert_eq!(
            project(backup, None).0,
            "Mix · Backup 2026-01-02 03:14:15.000 UTC"
        );
    }

    #[test]
    fn duplicate_names_keep_the_distinguishing_folder_above_a_shared_leaf() {
        let paths = [
            Path::new("Studio/Live/Takes/Mix.rizz"),
            Path::new("Studio/Demo/Takes/Mix.rizz"),
        ];
        let hint = folder(paths[0], paths.into_iter()).unwrap();
        assert_eq!(Path::new(&hint), Path::new("Live/Takes"));
        assert_eq!(folder(paths[0], std::iter::once(paths[0])), None);
    }
}
