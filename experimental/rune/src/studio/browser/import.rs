//! Portal-independent Ctrl+I. Files and a pasted path share the existing
//! verified browser worker; only its UI-thread completion publishes an edit.
use super::{ImportDestination, Mode, Palette, Studio};
use crate::Page;
use rizz_core::{ProjectId, TrackId};
use rune::{El, FileDialogOptions, TextEdit, TextStyle, Tx, el, text_input};
use std::path::{Path, PathBuf};

pub(super) struct Entry {
    pub(super) id: ProjectId,
    path: TextEdit,
    track: TrackId,
    revision: u64,
    running: bool,
}

fn target(s: &Studio) -> Option<TrackId> {
    s.song.doc().tracks().get(s.track).map(|t| t.id())
}

fn blocked(s: &Studio) -> bool {
    s.prompt.is_some()
        || s.record.active()
        || s.midiin.active()
        || s.performance_take.active()
        || s.automation.active()
        || crate::forge::pending(s)
        || s.song.ctl.undo_stack().in_gesture()
}

fn ready(s: &mut Studio) -> bool {
    if blocked(s) {
        s.notice = "Finish the current edit or take before importing".into();
    } else if s.song.ctl.browser_import_active() {
        s.notice = "Wait for the current import to finish".into();
    } else if target(s).is_none() {
        s.notice = "Add or select an audio track before importing".into();
    } else {
        return true;
    }
    false
}

pub(crate) fn open(s: &mut Studio, tx: &mut Tx) {
    if !ready(s) {
        return;
    }
    let Some(track) = target(s) else { return };
    crate::link::before_chooser(s);
    s.switch(Page::Browser);
    super::stop_preview(s);
    s.browser.user_presets.open = false;
    s.browser.mode = Mode::Files;
    s.browser.selected_forge = None;
    s.browser.selected_media = None;
    s.browser.selected_path = None;
    s.browser.search = TextEdit::default();
    super::reset_row_position(s);
    s.browser.import = Some(Entry {
        id: ProjectId::new(),
        path: TextEdit::default(),
        track,
        revision: s.song.ctl.document_revision(),
        running: false,
    });
    s.notice =
        "Select audio in Files or paste a full path · Enter imports at the playhead · Esc cancels"
            .into();
    // The main Browser page always mounts the path field. A floating
    // editor's Tx cannot transfer logical control focus across windows.
    if crate::float::Panel::from_window_key(tx.window_key()).is_some() {
        tx.focus_window("studio-main");
    } else {
        tx.focus_when_shown("import-path", true);
    }
    tx.instant();
}

pub(crate) fn native(s: &mut Studio, tx: &mut Tx) {
    if !ready(s) {
        return;
    }
    crate::link::before_chooser(s);
    let session = s.session_id;
    // The same bar can receive a new selection or pasted path while a
    // system chooser is outstanding. Its old reply cannot confirm that edit.
    let selection = |s: &Studio| {
        s.browser
            .import
            .as_ref()
            .map(|e| (e.id, e.path.text.clone()))
    };
    let entry = selection(s);
    let track = target(s);
    let revision = s.song.ctl.document_revision();
    let opts = FileDialogOptions {
        title: "Import audio at playhead".into(),
        ..Default::default()
    }
    .filter("WAV, FLAC or MP3", &["wav", "flac", "mp3"]);
    tx.open_file(opts, move |s: &mut Studio, answer, tx| {
        if session != s.session_id || s.prompt.is_some() || entry != selection(s) {
            return;
        }
        if track != target(s) || revision != s.song.ctl.document_revision() {
            s.notice = "Project or track changed · press Ctrl+I again".into();
            return;
        }
        match answer {
            Ok(None) => s.notice = "File selection cancelled".into(),
            _ if !ready(s) => (),
            Ok(Some(path)) if entry.is_some() => {
                select(s, Some(&path));
                confirm(s);
            }
            Ok(Some(path)) => s.import(&path),
            Err(error) => {
                if entry.is_none() {
                    open(s, tx);
                } else {
                    tx.focus("import-path", true);
                }
                s.notice = format!(
                    "Chooser unavailable · select in Files or paste a full path and press Enter · {error}"
                );
            }
        }
    });
}

pub(super) fn select(s: &mut Studio, path: Option<&Path>) {
    if let Some(entry) = &mut s.browser.import
        && !entry.running
    {
        // A lossy display name could point to a different file.
        entry.path = TextEdit::new(path.and_then(Path::to_str).unwrap_or_default());
    }
}

pub(super) fn confirm(s: &mut Studio) {
    if !ready(s) || cancel_if_stale(s) {
        return;
    }
    let Some(entry) = &s.browser.import else {
        return;
    };
    let path = PathBuf::from(&entry.path.text);
    if !path.is_absolute() || entry.path.text.contains(['\0', '\n', '\r']) {
        s.notice =
            "Select a file or enter a full local UTF-8 path, including the drive or leading /"
                .into();
        return;
    }
    if !path.extension().is_some_and(|ext| {
        ["wav", "wave", "flac", "mp3"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
    }) {
        s.notice = "Choose a WAV, FLAC or MP3 audio file, not a project or folder".into();
        return;
    }
    super::stop_preview(s);
    super::start_file_import(
        s,
        &path,
        Some(s.track),
        s.position,
        ImportDestination::SelectedTrack,
    );
    if let Some(entry) = &mut s.browser.import {
        entry.running = s.song.ctl.browser_import_active();
    }
}

pub(crate) fn dismiss(s: &mut Studio) {
    if let Some(entry) = s.browser.import.take() {
        if entry.running {
            s.song.ctl.cancel_browser_import();
        }
        super::stop_preview(s);
        s.notice = "Import cancelled".into();
    }
}

/// A modal decision or an edit in another window can arrive while decoding.
/// Drop the receiver *before* the controller can publish that result.
pub(super) fn cancel_if_stale(s: &mut Studio) -> bool {
    let Some(entry) = &s.browser.import else {
        return false;
    };
    if s.page == Page::Browser
        && s.browser.mode == Mode::Files
        && entry.revision == s.song.ctl.document_revision()
        && Some(entry.track) == target(s)
        && !blocked(s)
    {
        return false;
    }
    dismiss(s);
    s.notice = "Import cancelled · finish any edits, select a track and press Ctrl+I again".into();
    true
}

/// Keyboard ownership for the inline import path. Activation, traversal and
/// focused-path editing keep their normal routes; other keys cannot edit the
/// hidden arrangement while the import is armed.
pub(crate) fn capture_path_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if s.page != Page::Browser || s.browser.mode != Mode::Files {
        return false;
    }
    let Some(entry) = s.browser.import.as_mut() else {
        return false;
    };
    if event.key == rune::Key::Escape {
        s.switch(Page::Arrange);
        tx.focus_when_shown("arrangement", true);
        tx.instant();
        return true;
    }
    if !crate::extended_modifier(tx) && event.edit_command_on(tx.key_platform()) == Some('a') {
        if entry.running {
            // The editor is replaced by progress while decoding. Swallow the
            // chord rather than selecting hidden arrangement clips.
            return true;
        }
        let end = entry.path.text.len();
        entry.path.set_selection(0, end);
        tx.focus("import-path", false);
        tx.instant();
        return true;
    }
    let visible_import_control =
        tx.focus_within("import-audio") || tx.focus_within("browser-rows-viewport");
    if tx.focus_within("import-path")
        || (visible_import_control
            && (matches!(
                event.key,
                rune::Key::Enter
                    | rune::Key::Tab
                    | rune::Key::Left
                    | rune::Key::Right
                    | rune::Key::Up
                    | rune::Key::Down
                    | rune::Key::Home
                    | rune::Key::End
                    | rune::Key::PageUp
                    | rune::Key::PageDown
                    | rune::Key::Modifier { .. }
                    | rune::Key::Media(_)
            ) || matches!(&event.key, rune::Key::Text(key) if key == " ")))
        || matches!(event.key, rune::Key::Modifier { .. } | rune::Key::Media(_))
    {
        return false;
    }
    true
}

pub(super) fn finish(s: &mut Studio, success: bool) -> bool {
    let Some(entry) = &mut s.browser.import else {
        return false;
    };
    if !entry.running {
        return false;
    }
    entry.running = false;
    if success {
        s.browser.import = None;
    }
    true
}

pub(super) fn bar(s: &Studio, entry: &Entry, p: &Palette, w: f32) -> El {
    let u = p.scale;
    let width = (w - 304. * u).max(60. * u);
    let name = s
        .song
        .doc()
        .track(entry.track)
        .map_or("selected track", |t| t.name());
    let label = format!(
        "Import at playhead → {name}   ·   Select in Files or paste the full path to a WAV, FLAC or MP3"
    );
    let panel = el()
        .key("import-audio")
        .size(w, 68. * u)
        .fill(p.panel)
        .child(
            p.label(label, 13., 600., p.accent)
                .size(w - 24. * u, 20. * u)
                .truncate()
                .absolute(12. * u, 6. * u),
        )
        .child(
            p.control("cancel-import", "Cancel", 78., false, |s| {
                s.switch(Page::Arrange)
            })
            .absolute(w - 90. * u, 30. * u),
        );
    if entry.running {
        return panel.child(
            p.label(format!("Importing {}…", entry.path.text), 13., 500., p.ink)
                .size(w - 120. * u, 24. * u)
                .truncate()
                .absolute(12. * u, 34. * u),
        );
    }
    panel
        .child(
            text_input(&entry.path, TextStyle::new(14. * u, 500.))
                .key("import-path")
                .on_mount(|_: &mut Studio, tx| tx.focus("import-path", true))
                .label("Full path to an audio file")
                .single_line()
                .placeholder("Full audio file path", p.dim)
                .size(width, 34. * u)
                .padding(6. * u)
                .fill(p.bg)
                .color(p.ink)
                .focus_ring(1., 1., p.accent)
                .on_edit_opt(|s: &mut Studio| s.browser.import.as_mut().map(|e| &mut e.path))
                .on_submit(|s: &mut Studio, _| confirm(s))
                .absolute(12. * u, 27. * u),
        )
        .child(
            p.control("import-native", "System…", 94., false, |_| {})
                .on_press(native)
                .label("Choose audio with the system file picker")
                .absolute(width + 20. * u, 30. * u),
        )
        .child(
            p.control("confirm-import", "Import", 84., true, confirm)
                .absolute(width + 122. * u, 30. * u),
        )
}
