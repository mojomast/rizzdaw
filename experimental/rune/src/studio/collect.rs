use super::Studio;
use rune::{FileDialogOptions, Tx};
use std::path::Path;

#[cfg(test)]
#[path = "collect/tests.rs"]
mod tests;

pub fn start(s: &mut Studio, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Choose a parent folder for a copy · Active project stays open".into(),
        directory: s.song.ctl.source().parent().map(Into::into),
        ..Default::default()
    };
    s.choose_collect_folder(tx, Some(options));
}

/// Available even when the native picker never replies or reports Cancel.
pub fn start_path(s: &mut Studio, tx: &mut Tx) {
    s.choose_collect_folder(tx, None);
}

/// Both routes copy the live snapshot without saving or switching projects.
pub(crate) fn collect_into(s: &mut Studio, parent: &Path) -> bool {
    match s.song.ctl.collect_copy(parent) {
        Ok(path) => {
            // The controller can skip incomplete folders. Show its actual
            // destination before the footer truncates the absolute path.
            let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
            let status = if s.song.ctl.undo_stack().is_dirty() {
                " · Active edits still unsaved"
            } else {
                ""
            };
            s.notice = format!(
                "Collected copy · {}{status} · Move the whole folder with {} · Current session stays open: {}",
                folder.to_string_lossy(),
                path.display(),
                s.song.ctl.source().display()
            );
            true
        }
        Err(e) => {
            s.notice = format!("Collect failed: {e:#}");
            false
        }
    }
}
