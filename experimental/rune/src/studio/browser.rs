//! Production filesystem, sample-library and project-media browser.
//!
//! The view is a thin shell over `BrowserLibrary` and `BrowserPreview`: filesystem
//! enumeration, recursive indexing, waveform decode, peak construction and import
//! decoding all run on bounded workers owned by the controller layer. Rows are
//! virtualized, in-app drags carry typed file payloads, and corrupt or unreadable
//! files are shown as row/preview errors rather than aborting the browser.

use super::{Palette, Studio, edit::ctxmenu};
use rizz_core::{MediaId, MediaRef};
use rizzdaw_rune::controller::{
    BrowserImportPoll,
    browser_index::{
        self, BpmFilter, BrowserItem, BrowserLibrary, BrowserQuery, Category, FsEntry, ItemKind,
        LengthFilter, ListStatus, ScanStatus, SortKey, TypeFilter,
    },
    browser_preview::{BrowserPreview, PreviewData, PreviewStatus},
};
use rune::{
    El, FileDialogOptions, ScrollSpec, Shape, TextEdit, TextStyle, Tx, canvas, col, el, row,
    text_input,
};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[path = "browser/import.rs"]
pub(super) mod import;
#[path = "browser/user_presets.rs"]
mod user_presets;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Files,
    Library,
    Project,
    Forge,
}

/// Typed in-app payload carried by browser rows.
#[derive(Clone, Debug)]
pub struct BrowserFileDrag {
    pub path: PathBuf,
    pub project: Option<ProjectAudio>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectAudio {
    session: rizz_core::ProjectId,
    media: MediaId,
}

/// Typed in-app payload carrying one static Forge factory preset name.
#[derive(Clone, Debug)]
pub struct BrowserForgeDrag {
    pub preset: &'static str,
}

/// Where a browser import is intended to be used. Direct pad mapping is not yet
/// exposed by the sampler controller, so sampler drops currently place the source
/// on the relevant track where it can immediately be sliced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportDestination {
    #[default]
    Arrange,
    SelectedTrack,
    Sampler,
}

pub struct State {
    import: Option<import::Entry>,
    user_presets: user_presets::State,
    core: BrowserLibrary,
    preview: BrowserPreview,
    project_preview: Option<ProjectAudio>,
    search: TextEdit,
    mode: Mode,
    query: BrowserQuery,
    row_scroll: Rc<Cell<f32>>,
    row_height: Cell<f32>,
    row_viewport: Cell<f32>,
    row_count: Cell<usize>,
    /// `(path membership was computed for, visible in the current rows)` —
    /// written per frame while rows render so the poll can silence auditions
    /// that no longer belong to a visible row.
    selection_membership: std::cell::RefCell<(Option<PathBuf>, bool)>,
    active_row: usize,
    polled_row: isize,
    polled_preview_position: Option<f64>,
    selected_path: Option<PathBuf>,
    selected_media: Option<ProjectAudio>,
    selected_forge: Option<&'static str>,
    sounds: forge_sounds::State,
    forge_bank: String,
    forge_genre: String,
    forge_character: String,
    import_destination: ImportDestination,
}

pub fn open_forge(s: &mut Studio) {
    import::dismiss(s);
    s.browser.user_presets.open = false;
    s.browser.mode = Mode::Forge;
    reset_row_position(s);
    if let Some(row) = row_at(s, 0) {
        select_row(s, &row);
    }
    s.switch(super::Page::Browser);
}

impl State {
    /// Whether browser-owned background metadata, decode, or preset rendering
    /// is still producing the visible state.
    pub fn work_active(&self) -> bool {
        self.user_presets.busy()
            || self.preview.is_busy()
            || self.core.is_scanning()
            || matches!(self.core.list_status(), ListStatus::Loading)
    }

    pub fn new(config_dir: &Path) -> Self {
        let core = BrowserLibrary::new(config_dir);
        let preview = BrowserPreview::new(config_dir.join("browser"));
        let query = core.preferences().query.clone();
        let volume = core.preferences().volume;
        let mut state = Self {
            import: None,
            user_presets: Default::default(),
            core,
            preview,
            project_preview: None,
            search: TextEdit::default(),
            mode: Mode::Files,
            query,
            row_scroll: Rc::new(Cell::new(0.0)),
            row_height: Cell::new(32.0),
            row_viewport: Cell::new(32.0),
            row_count: Cell::new(0),
            selection_membership: std::cell::RefCell::new((None, false)),
            active_row: 0,
            polled_row: 0,
            polled_preview_position: None,
            selected_path: None,
            selected_media: None,
            selected_forge: None,
            sounds: Default::default(),
            forge_bank: String::new(),
            forge_genre: String::new(),
            forge_character: String::new(),
            import_destination: ImportDestination::Arrange,
        };
        state.preview.set_volume(volume);
        if !state.core.preferences().sample_roots.is_empty() {
            state.core.start_scan();
        }
        state
    }
}

#[derive(Clone, Debug)]
struct Row {
    path: PathBuf,
    name: String,
    directory: String,
    extension: String,
    kind: ItemKind,
    size: u64,
    modified_ms: u64,
    duration_seconds: Option<f64>,
    size_label: String,
    length_label: String,
    bpm_label: String,
    bpm: Option<f64>,
    musical_key: Option<String>,
    is_dir: bool,
    media: Option<ProjectAudio>,
    forge: Option<&'static str>,
}

impl Row {
    fn audio(&self) -> bool {
        !self.is_dir && self.kind == ItemKind::Audio
    }
}

fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    format!(
        "{}…",
        text.chars().take(max.saturating_sub(1)).collect::<String>()
    )
}

fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\")
        .map(str::to_owned)
        .unwrap_or(text)
}

fn path_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

fn format_size(size: u64) -> String {
    if size >= 1 << 30 {
        format!("{:.1} GB", size as f64 / f64::from(1u32 << 30))
    } else if size >= 1 << 20 {
        format!("{:.1} MB", size as f64 / f64::from(1u32 << 20))
    } else if size >= 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else {
        format!("{size} B")
    }
}

fn format_duration(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds else {
        return "—".into();
    };
    let total = seconds.max(0.0).round() as u64;
    if total >= 60 {
        format!("{}:{:02}", total / 60, total % 60)
    } else {
        format!("{seconds:.1}s")
    }
}

fn persist_query(s: &mut Studio) {
    let query = s.browser.query.clone();
    let volume = s.browser.preview.volume();
    s.browser.core.set_query_options(query, volume);
    s.browser.row_scroll.set(0.0);
    s.browser.polled_row = 0;
    s.browser.active_row = 0;
}

fn item_row(item: &BrowserItem) -> Row {
    Row {
        path: item.path.clone(),
        name: item.name.clone(),
        directory: display_path(Path::new(&item.directory)),
        extension: item.extension.clone(),
        kind: item.kind,
        size: item.size,
        modified_ms: item.modified_ms,
        duration_seconds: item.duration_seconds,
        size_label: String::new(),
        length_label: String::new(),
        bpm_label: String::new(),
        bpm: item.bpm,
        musical_key: item.key.clone(),
        is_dir: false,
        media: None,
        forge: None,
    }
}

fn entry_matches(entry: &FsEntry, text: &str, query: &BrowserQuery) -> bool {
    if entry.is_dir {
        return true;
    }
    let tags = browser_index::normalize(&entry.name)
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let item = BrowserItem {
        path: entry.path.clone(),
        name: entry.name.clone(),
        directory: entry.path.parent().map(display_path).unwrap_or_default(),
        extension: entry
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_lowercase(),
        kind: entry.kind,
        category: Category::Sample,
        size: entry.size,
        modified_ms: entry.modified_ms,
        duration_seconds: None,
        sample_rate: None,
        channels: None,
        bpm: None,
        key: None,
        // Folder navigation carries no scan metadata; facet terms simply
        // match nothing until the library scan covers the file.
        genre: String::new(),
        character: String::new(),
        search: browser_index::normalize(&format!("{} {}", entry.name, entry.path.display())),
        tags,
    };
    query.matches(&item, text)
}

fn entry_row(entry: &FsEntry) -> Row {
    Row {
        path: entry.path.clone(),
        name: entry.name.clone(),
        directory: entry.path.parent().map(display_path).unwrap_or_default(),
        extension: if entry.is_dir {
            "folder".into()
        } else {
            entry
                .path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default()
                .to_lowercase()
        },
        kind: entry.kind,
        size: entry.size,
        modified_ms: entry.modified_ms,
        duration_seconds: None,
        size_label: String::new(),
        length_label: String::new(),
        bpm_label: String::new(),
        bpm: None,
        musical_key: None,
        is_dir: entry.is_dir,
        media: None,
        forge: None,
    }
}

fn project_row(s: &Studio, media: &MediaRef) -> Row {
    // A display hint only. Resolve the actual audio on the worker.
    let path = media
        .path_relative()
        .and_then(|rel| s.song.ctl.source().parent().map(|root| root.join(rel)))
        .unwrap_or_else(|| PathBuf::from(media.path_absolute()));
    Row {
        name: path_name(&path),
        directory: media
            .path_relative()
            .unwrap_or(media.path_absolute())
            .rsplit(['/', '\\'])
            .nth(1)
            .unwrap_or("Project media")
            .to_owned(),
        extension: path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_lowercase(),
        kind: ItemKind::Audio,
        size: media.length_frames() * u64::from(media.channels()) * 4,
        modified_ms: 0,
        duration_seconds: Some(media.length_frames() as f64 / f64::from(media.native_rate())),
        size_label: String::new(),
        length_label: String::new(),
        bpm_label: String::new(),
        bpm: None,
        musical_key: None,
        is_dir: false,
        media: Some(ProjectAudio {
            session: s.session_id,
            media: media.id(),
        }),
        forge: None,
        path,
    }
}

fn forge_row(preset: &'static rizz_dsp::forge::presets::Preset) -> Row {
    Row {
        // The filtered index changes even if this preset stays visible.
        path: PathBuf::from(format!("forge/{}", preset.name)),
        name: preset.name.into(),
        directory: preset.bank.into(),
        extension: preset.genre.into(),
        kind: ItemKind::Other,
        size: 0,
        modified_ms: 0,
        duration_seconds: None,
        size_label: preset.character.into(),
        length_label: if preset.rates.len() == 1 {
            preset.rates[0].into()
        } else {
            format!("{} +{}", preset.rates[0], preset.rates.len() - 1)
        },
        bpm_label: if preset.has_macros() {
            "M1–M4".into()
        } else {
            "fixed".into()
        },
        bpm: None,
        musical_key: Some(super::browser_forge::key_range_name(preset)),
        is_dir: false,
        media: None,
        forge: Some(preset.name),
    }
}

fn project_matches(path: &Path, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let haystack = browser_index::normalize(&format!("{} {}", path_name(path), path.display()));
    needle
        .split_whitespace()
        .all(|token| haystack.contains(token))
}

fn compare_case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

fn compare_entries(a: &FsEntry, b: &FsEntry, query: &BrowserQuery) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if a.is_dir != b.is_dir {
        return if a.is_dir {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    let ordering = match query.sort {
        SortKey::Name => compare_case_insensitive(&a.name, &b.name),
        SortKey::Path => a.path.cmp(&b.path),
        SortKey::Size => a.size.cmp(&b.size),
        SortKey::Type => a
            .path
            .extension()
            .cmp(&b.path.extension())
            .then_with(|| a.name.cmp(&b.name)),
        SortKey::Length | SortKey::Bpm => compare_case_insensitive(&a.name, &b.name),
    }
    .then_with(|| compare_case_insensitive(&a.name, &b.name));
    if query.ascending {
        ordering
    } else {
        ordering.reverse()
    }
}

fn compare_rows(a: &Row, b: &Row, query: &BrowserQuery) -> std::cmp::Ordering {
    let ordering = match query.sort {
        SortKey::Name => compare_case_insensitive(&a.name, &b.name),
        SortKey::Path => a.path.cmp(&b.path),
        SortKey::Size => a.size.cmp(&b.size),
        SortKey::Type => a
            .extension
            .cmp(&b.extension)
            .then_with(|| compare_case_insensitive(&a.name, &b.name)),
        SortKey::Length => option_cmp(a.duration_seconds, b.duration_seconds)
            .then_with(|| compare_case_insensitive(&a.name, &b.name)),
        SortKey::Bpm => {
            option_cmp(a.bpm, b.bpm).then_with(|| compare_case_insensitive(&a.name, &b.name))
        }
    }
    .then_with(|| compare_case_insensitive(&a.name, &b.name));
    if query.ascending {
        ordering
    } else {
        ordering.reverse()
    }
}

fn option_cmp<T: PartialOrd>(a: Option<T>, b: Option<T>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

/// Collect only the rows that can intersect the viewport. Filtering and sorting
/// still inspect lightweight metadata, but large libraries do not allocate a UI
/// row for every indexed file on every frame.
/// Record whether the current selection is among the rows the active mode
/// and filters produce. The poll silences auditions whose row is filtered
/// out; pairing the path with the verdict keeps a brand-new selection from
/// being silenced by a verdict rendered before it existed.
fn note_selection_membership(s: &Studio, mut paths: impl Iterator<Item = PathBuf>) {
    let verdict = match &s.browser.selected_path {
        Some(selected) => paths.any(|path| &path == selected),
        None => false,
    };
    *s.browser.selection_membership.borrow_mut() = (s.browser.selected_path.clone(), verdict);
}

fn collect_rows_window(s: &Studio, first: usize, visible: usize) -> (usize, Vec<(usize, Row)>) {
    let text = s.browser.search.text.clone();
    match s.browser.mode {
        Mode::Forge => {
            let presets = super::browser_forge::filtered(
                &text,
                &s.browser.forge_bank,
                &s.browser.forge_genre,
                &s.browser.forge_character,
                &s.browser.query.key,
            );
            let mut rows = presets.into_iter().map(forge_row).collect::<Vec<_>>();
            rows.sort_by(|a, b| compare_rows(a, b, &s.browser.query));
            let total = rows.len();
            note_selection_membership(s, rows.iter().map(|row| row.path.clone()));
            let first = first.min(total.saturating_sub(visible));
            let rows = rows
                .into_iter()
                .enumerate()
                .skip(first)
                .take(visible)
                .collect();
            (total, rows)
        }
        Mode::Project => {
            let needle = browser_index::normalize(&text);
            let mut rows = s
                .song
                .doc()
                .media()
                .values()
                .map(|media| project_row(s, media))
                .filter(|row| project_matches(&row.path, &needle))
                .collect::<Vec<_>>();
            rows.sort_by(|a, b| compare_rows(a, b, &s.browser.query));
            let total = rows.len();
            note_selection_membership(s, rows.iter().map(|row| row.path.clone()));
            let first = first.min(total.saturating_sub(visible));
            let rows = rows
                .into_iter()
                .enumerate()
                .skip(first)
                .take(visible)
                .collect();
            (total, rows)
        }
        Mode::Library => {
            let refs = s.browser.core.query(&text, &s.browser.query);
            let total = refs.len();
            note_selection_membership(s, refs.iter().map(|item| item.path.clone()));
            let first = first.min(total.saturating_sub(visible));
            let rows = refs
                .into_iter()
                .enumerate()
                .skip(first)
                .take(visible)
                .map(|(index, item)| (index, item_row(item)))
                .collect();
            (total, rows)
        }
        Mode::Files => {
            let mut refs = s
                .browser
                .core
                .listing()
                .map(|listing| {
                    listing
                        .entries
                        .iter()
                        .filter(|entry| entry_matches(entry, &text, &s.browser.query))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            refs.sort_by(|a, b| compare_entries(a, b, &s.browser.query));
            let total = refs.len();
            note_selection_membership(s, refs.iter().map(|entry| entry.path.clone()));
            let first = first.min(total.saturating_sub(visible));
            let rows = refs
                .into_iter()
                .enumerate()
                .skip(first)
                .take(visible)
                .map(|(index, entry)| (index, entry_row(entry)))
                .collect();
            (total, rows)
        }
    }
}

fn reset_row_position(s: &mut Studio) {
    s.browser.row_scroll.set(0.0);
    s.browser.polled_row = 0;
    s.browser.active_row = 0;
}

fn row_at(s: &Studio, target: usize) -> Option<Row> {
    collect_rows_window(s, target, 1)
        .1
        .into_iter()
        .find_map(|(index, row)| (index == target).then_some(row))
}

fn reveal_row(s: &mut Studio, tx: &mut Tx, index: usize) {
    let row_h = s.browser.row_height.get().max(1.0);
    let viewport_h = s.browser.row_viewport.get().max(row_h);
    let top = index as f32 * row_h;
    let bottom = top + row_h;
    let scroll = s.browser.row_scroll.get();
    let next = if top < scroll {
        Some(top)
    } else if bottom > scroll + viewport_h {
        Some(bottom - viewport_h)
    } else {
        None
    };
    if let Some(next) = next {
        let total = s.browser.row_count.get() as f32 * row_h;
        let next = next.clamp(0.0, (total - viewport_h).max(0.0));
        s.browser.row_scroll.set(next);
        tx.scroll_to_y("browser-rows-viewport", next);
    }
}

fn move_row_focus(s: &mut Studio, tx: &mut Tx, target: usize) {
    let total = s.browser.row_count.get();
    if total == 0 {
        return;
    }
    let next = target.min(total - 1);
    if next != s.browser.active_row {
        s.browser.active_row = next;
    }
    reveal_row(s, tx, next);
    tx.instant();
}

fn activate_row(s: &mut Studio, tx: &mut Tx, import: bool) {
    let index = s.browser.active_row;
    let Some(row) = row_at(s, index) else {
        return;
    };
    if import && let Some(preset) = row.forge {
        super::browser_forge::apply(s, preset, s.track);
    } else if import && row.audio() {
        import_row(s, &row);
    } else {
        select_row(s, &row);
    }
    tx.instant();
}

fn rows_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let total = s.browser.row_count.get();
    if total == 0 {
        return false;
    }
    // On Windows and Linux Rune sets both cmd and ctrl for Control.
    if event.mods.alt || event.mods.logo || (event.mods.cmd && !event.mods.ctrl) {
        return false;
    }
    let current = s.browser.active_row.min(total - 1);
    let page = (s.browser.row_viewport.get() / s.browser.row_height.get().max(1.0))
        .floor()
        .max(1.0) as usize;
    let target = match event.key {
        rune::Key::Up if !event.mods.ctrl => current.saturating_sub(1),
        rune::Key::Down if !event.mods.ctrl => (current + 1).min(total - 1),
        rune::Key::Home if !event.mods.ctrl => 0,
        rune::Key::End if !event.mods.ctrl => total - 1,
        rune::Key::PageUp if !event.mods.ctrl => current.saturating_sub(page),
        rune::Key::PageDown if !event.mods.ctrl => (current + page).min(total - 1),
        rune::Key::Enter => {
            activate_row(s, tx, event.mods.ctrl);
            return true;
        }
        rune::Key::Text(ref key) if key == " " && !event.mods.ctrl => {
            activate_row(s, tx, false);
            return true;
        }
        _ => return false,
    };
    move_row_focus(s, tx, target);
    true
}

fn select_row(s: &mut Studio, row: &Row) {
    if s.browser.mode == Mode::Files {
        import::select(s, row.audio().then_some(row.path.as_path()));
    }
    if row.is_dir {
        s.browser.project_preview = None;
        s.browser.preview.clear();
        s.browser.mode = Mode::Files;
        s.browser.core.navigate_to(row.path.clone());
        reset_row_position(s);
        return;
    }
    s.browser.selected_path = Some(row.path.clone());
    s.browser.selected_media = row.media;
    if let Some(preset_name) = row.forge {
        s.browser.project_preview = None;
        s.browser.selected_forge = Some(preset_name);
        if let Some(preset) = rizz_dsp::forge::presets::find(preset_name) {
            let key = super::browser_forge::audition_key(preset, &s.browser.query.key);
            let tempo = s.song.doc().tempo().get();
            s.browser.preview.select_forge_preset(
                preset_name,
                tempo,
                key,
                crate::preview_allowed(s),
            );
            if !crate::preview_allowed(s) {
                stop_preview(s);
            }
        }
        return;
    }
    s.browser.selected_forge = None;
    if row.audio() {
        preview_audio(s, &row.path, row.media, row.size, row.modified_ms);
    } else {
        s.browser.project_preview = None;
        s.browser.preview.clear();
    }
}

fn preview_audio(
    s: &mut Studio,
    path: &Path,
    project: Option<ProjectAudio>,
    size: u64,
    modified_ms: u64,
) {
    if let Some(source) = project {
        let recording = s
            .song
            .doc()
            .media()
            .get(&source.media)
            .cloned()
            .filter(|_| source.session == s.session_id)
            .zip(s.song.ctl.native_audio(source.media));
        let Some((media, native)) = recording else {
            s.browser.preview.clear();
            s.browser.project_preview = None;
            s.notice = "Project audio no longer available".into();
            return;
        };
        s.browser.preview.select_project(
            path,
            s.song.ctl.source(),
            media,
            native,
            crate::preview_allowed(s),
        );
        if !crate::preview_allowed(s) {
            stop_preview(s);
        }
    } else {
        if s.browser.project_preview.is_some() {
            s.browser.preview.clear();
        }
        s.browser
            .preview
            .select_with_output(path, size, modified_ms, crate::preview_allowed(s));
        if !crate::preview_allowed(s) {
            stop_preview(s);
        }
    }
    s.browser.project_preview = project;
}

fn preview_selected(s: &Studio, path: &Path, project: Option<ProjectAudio>) -> bool {
    s.browser.project_preview == project
        && match project {
            Some(source) => {
                source.session == s.session_id
                    && s.song.doc().media().contains_key(&source.media)
                    && (s.browser.preview.is_busy() || s.browser.preview.current().is_some())
            }
            None => s.browser.preview.selected_path() == Some(path),
        }
}

// Only the accepted decode knows which location matched the recording.
fn file_action_path<'a>(
    s: &'a Studio,
    hint: &'a Path,
    project: Option<ProjectAudio>,
) -> Option<&'a Path> {
    if project.is_none() {
        return Some(hint);
    }
    if project != s.browser.selected_media || !preview_selected(s, hint, project) {
        return None;
    }
    s.browser
        .preview
        .current()
        .map(|data| data.key.path.as_path())
}

fn favourite_target(s: &Studio) -> Option<&Path> {
    match s.browser.selected_path.as_deref() {
        Some(path) => file_action_path(s, path, s.browser.selected_media),
        None => Some(s.browser.core.current_folder()),
    }
}

fn toggle_selected_favourite(s: &mut Studio) {
    if let Some(path) = favourite_target(s).map(Path::to_path_buf) {
        s.browser.core.toggle_favourite(&path);
    } else {
        s.notice = "Preview the project recording first to verify its location".into();
    }
}

fn select_context_row(s: &mut Studio, row: &Row, index: usize) {
    // Secondary selection changes the highlighted row without auditioning.
    // Confirm must still follow that row after the context menu closes.
    if !preview_selected(s, &row.path, row.media) {
        s.browser.project_preview = None;
        s.browser.preview.clear();
    }
    if s.browser.mode == Mode::Files {
        import::select(s, row.audio().then_some(row.path.as_path()));
    }
    s.browser.active_row = index;
    s.browser.selected_path = Some(row.path.clone());
    s.browser.selected_media = row.media;
    s.browser.selected_forge = None;
}

fn import_row(s: &mut Studio, row: &Row) {
    if row.media.is_none() && s.browser.import.is_some() && s.browser.mode == Mode::Files {
        import::select(s, Some(&row.path));
        import::confirm(s);
    } else {
        start_row_import(
            s,
            &row.path,
            row.media,
            None,
            s.position,
            s.browser.import_destination,
        );
    }
}

#[cfg(feature = "manifold-experimental")]
pub(super) fn import_grain_print(
    s: &mut Studio,
    file: &rizzdaw_rune::controller::manifold::grain_voice::print::Published,
    tick: i64,
) -> anyhow::Result<()> {
    s.song
        .ctl
        .start_grain_import(file, tick, s.browser.preview.peak_cache())?;
    s.notice = "Importing grain WAV to arrangement on a new track".into();
    Ok(())
}

pub fn start_file_import(
    s: &mut Studio,
    path: &Path,
    lane: Option<usize>,
    tick: i64,
    destination: ImportDestination,
) {
    start_row_import(s, path, None, lane, tick, destination);
}

pub(super) fn start_row_import(
    s: &mut Studio,
    path: &Path,
    project: Option<ProjectAudio>,
    lane: Option<usize>,
    tick: i64,
    destination: ImportDestination,
) {
    if s.performance_take.active() {
        s.notice = "Keep or discard the MIDI take before importing audio".into();
        return;
    }
    if project.is_none()
        && !path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(browser_index::is_audio_extension)
    {
        s.notice = format!("{} is not a browser audio file", path.display());
        return;
    }
    let mut track = lane.and_then(|lane| s.song.doc().tracks().get(lane).map(|t| t.id()));
    if track.is_none() && destination != ImportDestination::Arrange {
        track = s.song.doc().tracks().get(s.track).map(|track| track.id());
    }
    // A missing lane means a new arrangement lane. Defer its creation to the
    // controller completion so `AddTrack` + `AddMedia` + `AddClip` are one undo
    // entry rather than a synchronous half-created target.
    let creates_track = track.is_none();
    let peaks = Some(s.browser.preview.peak_cache());
    let import = match project {
        Some(source) if source.session != s.session_id => {
            s.notice = "Project changed · select audio again".into();
            return;
        }
        Some(source) => s
            .song
            .ctl
            .start_project_browser_import(source.media, track, tick, peaks),
        None => s.song.ctl.start_browser_import(path, track, tick, peaks),
    };
    match import {
        Ok(()) => {
            let target = match destination {
                ImportDestination::Arrange => "arrangement",
                ImportDestination::SelectedTrack => "selected track",
                ImportDestination::Sampler => "track for slicing",
            };
            s.notice = format!(
                "Importing {} to {target}{}",
                path.display(),
                if creates_track { " on a new track" } else { "" }
            );
        }
        Err(error) => s.notice = format!("Browser import: {error:#}"),
    }
}

fn browser_entries(s: &Studio) -> Vec<ctxmenu::Entry> {
    use ctxmenu::Entry as Menu;
    let Some(ctxmenu::Target::Browser {
        path,
        project,
        is_dir,
        audio,
    }) = s.edit.context.open_target()
    else {
        return Vec::new();
    };
    let mut list = Vec::new();
    if *audio {
        let has_track = !s.song.doc().tracks().is_empty();
        let selected = preview_selected(s, path, *project);
        let playing = selected
            && (s.browser.preview.is_playing()
                || (crate::preview_allowed(s) && s.browser.preview.playback_pending()));
        list.extend([
            Menu::item(
                "ctx-browser-import-selected",
                "Import at playhead",
                "",
                has_track,
            ),
            Menu::item("ctx-browser-import-new", "Import onto new track", "", true),
            Menu::separator(),
            Menu::check("ctx-browser-preview", "Preview", "", playing),
        ]);
    }
    let Some(path) = file_action_path(s, path, *project) else {
        list.push(Menu::item(
            "ctx-browser-location-pending",
            "Preview first to verify file location",
            "",
            false,
        ));
        return list;
    };
    list.push(Menu::check(
        "ctx-browser-favourite",
        "Favourite",
        "",
        s.browser.core.is_favourite(path),
    ));
    list.push(Menu::separator());
    list.push(Menu::item(
        "ctx-browser-reveal",
        match (cfg!(windows), *is_dir) {
            (true, true) => "Reveal folder in Explorer",
            (true, false) => "Reveal in Explorer",
            (false, true) => "Reveal folder in file manager",
            (false, false) => "Reveal in file manager",
        },
        "",
        true,
    ));
    list
}

fn browser_execute(s: &mut Studio, tx: &mut Tx, key: &str, target: &ctxmenu::Target) {
    let ctxmenu::Target::Browser {
        path,
        project,
        audio,
        ..
    } = target
    else {
        return;
    };
    match key {
        "ctx-browser-import-selected" if *audio && project.is_some() => {
            start_row_import(
                s,
                path,
                *project,
                Some(s.track),
                s.position,
                ImportDestination::SelectedTrack,
            );
        }
        "ctx-browser-import-selected"
            if *audio && s.browser.import.is_some() && s.browser.mode == Mode::Files =>
        {
            import::select(s, Some(path));
            import::confirm(s);
        }
        "ctx-browser-import-selected" if *audio => s.import(path),
        "ctx-browser-import-new" if *audio => {
            import::dismiss(s);
            let tick = s.position;
            start_row_import(s, path, *project, None, tick, ImportDestination::Arrange);
        }
        "ctx-browser-preview" if *audio => {
            if !preview_selected(s, path, *project) {
                let (size, modified_ms) = s.browser.core.file_stamp(path).unwrap_or((0, 0));
                preview_audio(s, path, *project, size, modified_ms);
            } else {
                s.browser.preview.request_toggle(crate::preview_allowed(s));
            }
        }
        "ctx-browser-favourite" | "ctx-browser-reveal" => {
            let Some(path) = file_action_path(s, path, *project).map(Path::to_path_buf) else {
                s.notice = "Preview the project recording first to verify its location".into();
                return;
            };
            if key == "ctx-browser-favourite" {
                s.browser.core.toggle_favourite(&path);
            } else if let Err(error) = tx.reveal_path(path) {
                s.notice = format!("Reveal browser file: {error}");
            }
        }
        _ => {}
    }
}

pub(super) fn stop_preview(s: &mut Studio) {
    s.browser.preview.stop();
}

fn invalidate_stale_preview(s: &mut Studio) -> bool {
    let mut changed = false;
    if s.browser.project_preview.is_some_and(|source| {
        source.session != s.session_id || !s.song.doc().media().contains_key(&source.media)
    }) {
        clear_preview(s);
        changed = true;
    }
    // An audition belongs to a visible row: filtering the selection out —
    // above all into an empty filtered list — silences playback and pending
    // playback without wiping the selection or the decoded preview.
    let audition_stale = {
        let membership = s.browser.selection_membership.borrow();
        s.browser.selected_path.is_some()
            && membership.0 == s.browser.selected_path
            && !membership.1
    };
    if audition_stale && (s.browser.preview.is_playing() || s.browser.preview.playback_pending()) {
        s.browser.preview.silence();
        changed = true;
    }
    changed
}

// The float may collect results between main-window polls. Revalidate
// ownership at the point of use, without consuming transport telemetry.
pub(super) fn commit_preview(s: &mut Studio, tx: &mut Tx, allowed: bool) -> bool {
    let stale = invalidate_stale_preview(s);
    let preview = &mut s.browser.preview;
    let pending = preview.playback_pending();
    let playing = preview.is_playing();
    let active = preview.sync_playback(allowed);
    if active || preview.playback_pending() {
        tx.wake_after(std::time::Duration::from_millis(16));
    }
    // A timer wakes the poll, but only a change repaints the waveform and
    // wakes a floating Browser peer. Sample the cursor on the control thread.
    let position = active.then(|| preview.position_fraction());
    let moved = position != s.browser.polled_preview_position;
    s.browser.polled_preview_position = position;
    stale || moved || pending != preview.playback_pending() || playing != active
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let mut changed = s.browser.core.poll();
    changed |= user_presets::poll(s, tx);
    let row_height = s.browser.row_height.get().max(1.0);
    let row = (s.browser.row_scroll.get() / row_height).floor() as isize;
    if row != s.browser.polled_row {
        s.browser.polled_row = row;
        changed = true;
    }
    changed |= s.browser.preview.poll();
    changed |= invalidate_stale_preview(s);
    let auditioning = s.browser.preview.is_playing() || s.browser.preview.playback_pending();
    changed |= import::cancel_if_stale(s);
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    {
        changed |= crate::grain_panel::guard_import(s);
    }
    // Rows and drops have no Ctrl+I entry. Retire their receiver before either
    // window can publish an edit against the take's unchanged revision.
    if s.performance_take.active() && s.song.ctl.browser_import_active() {
        s.song.ctl.cancel_browser_import();
        s.notice = "Import cancelled · Keep or discard the MIDI take, then retry".into();
        changed = true;
    }
    let import_active = s.song.ctl.browser_import_active();
    match s.song.ctl.poll_browser_import() {
        BrowserImportPoll::None | BrowserImportPoll::Running => {}
        BrowserImportPoll::Finished(Ok(done)) => {
            let location = s
                .song
                .doc()
                .tracks()
                .iter()
                .position(|track| track.id() == done.track)
                .and_then(|track_index| {
                    s.song.doc().tracks()[track_index]
                        .clips()
                        .iter()
                        .position(|clip| clip.id() == done.clip)
                        .map(|clip_index| (track_index, clip_index))
                });
            if let (Some((track_index, clip_index)), Some(peaks)) = (location, done.peaks.clone()) {
                let media = s.song.doc().tracks()[track_index].clips()[clip_index].media();
                s.song.peaks.insert(media, peaks);
            }
            // Reindex after inserting worker-built peaks. This keeps both hit-testing
            // and waveform construction off the interactive import completion path.
            s.song.reindex();
            if let Some((track_index, clip_index)) = location {
                s.select_clip(track_index, clip_index);
            }
            #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
            crate::grain_panel::on_print_imported(s, done.track, done.clip);
            if import::finish(s, true) {
                s.switch(crate::Page::Arrange);
                if crate::float::Panel::from_window_key(tx.window_key()).is_some() {
                    // Arrangement requests logical focus on mount in the main window.
                    tx.focus_window("studio-main");
                } else {
                    tx.focus_when_shown("arrangement", true);
                }
            }
            s.notice = format!(
                "Imported {}{}",
                display_path(&done.path),
                if done.created_track {
                    " on a new track"
                } else {
                    ""
                }
            );
            changed = true;
        }
        BrowserImportPoll::Finished(Err(error)) => {
            if import::finish(s, false) {
                s.notice = format!(
                    "Import failed: {error} · check the path or choose another WAV, FLAC or MP3"
                );
                tx.focus_when_shown("import-path", true);
            } else {
                s.notice = format!("Browser import failed: {error}");
            }
            changed = true;
        }
    }
    if auditioning
        || import_active
        || s.browser.preview.is_busy()
        || s.browser.core.is_scanning()
        || matches!(s.browser.core.list_status(), ListStatus::Loading)
    {
        // Background workers do not wake the app by themselves. Keep a light
        // timer while one is active; idle browsers still draw no frames.
        tx.wake_after(std::time::Duration::from_millis(16));
    }
    if changed {
        tx.instant();
    }
    changed
}

fn mode_button(p: &Palette, mode: Mode, current: Mode, name: &str, width: f32) -> El {
    p.control(
        &format!("browser-mode-{name}"),
        name,
        width,
        mode == current,
        move |s| {
            if mode != Mode::Files {
                import::dismiss(s);
            }
            s.browser.mode = mode;
            if mode != Mode::Forge {
                s.browser.selected_forge = None;
            }
            reset_row_position(s);
        },
    )
}

fn location_button(p: &Palette, key: String, path: PathBuf, width: f32) -> El {
    let name = path_name(&path);
    let audio = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(browser_index::is_audio_extension);
    p.control(&key, &short(&name, 23), width, false, move |_| {})
        .label(format!("Open {}", path.display()))
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            import::select(s, audio.then_some(path.as_path()));
            if audio {
                let (size, modified_ms) = s.browser.core.file_stamp(&path).unwrap_or((0, 0));
                s.browser.selected_forge = None;
                s.browser.selected_media = None;
                preview_audio(s, &path, None, size, modified_ms);
                s.browser.selected_path = Some(path.clone());
            } else {
                s.browser.mode = Mode::Files;
                s.browser.core.navigate_to(path.clone());
                reset_row_position(s);
            }
            tx.instant();
        })
}

fn breadcrumb_segments(path: &Path) -> (bool, Vec<PathBuf>) {
    let mut segments: Vec<PathBuf> = path.ancestors().map(Path::to_path_buf).collect();
    segments.reverse();
    let omitted = segments.len() > 4;
    if omitted {
        let keep_from = segments.len() - 4;
        segments = segments.split_off(keep_from);
    }
    (omitted, segments)
}

fn breadcrumb_width(path: &Path) -> f32 {
    (path_name(path).chars().count() as f32 * 6.5 + 24.).clamp(46., 150.)
}

fn sidebar(s: &Studio, p: &Palette, width: f32, height: f32) -> El {
    let u = p.scale;
    let logical_w = (width / u - 20.).max(120.);
    let mut panel = col()
        .key("browser-sidebar")
        .size(width, height)
        .padding(10. * u)
        .gap(6. * u)
        .fill(p.bg)
        .scroll(ScrollSpec::default())
        .child(p.label("BROWSER", 13., 780., p.accent).h(22. * u))
        .child(
            row()
                .gap(4. * u)
                .h(30. * u)
                .child(mode_button(p, Mode::Files, s.browser.mode, "Files", 58.))
                .child(mode_button(
                    p,
                    Mode::Library,
                    s.browser.mode,
                    "Library",
                    66.,
                ))
                .child(mode_button(
                    p,
                    Mode::Project,
                    s.browser.mode,
                    "Project",
                    66.,
                )),
        )
        .child(
            row()
                .gap(4. * u)
                .h(30. * u)
                .child(mode_button(p, Mode::Forge, s.browser.mode, "Forge", 66.))
                .child(
                    p.control("browser-user-bank", "User presets…", 128., false, |_| {})
                        .on_press(user_presets::open)
                        .press_on_return(),
                ),
        )
        .child(p.label("PLACES", 10.5, 760., p.dim).h(18. * u));
    for (index, path) in browser_index::system_locations().into_iter().enumerate() {
        panel = panel.child(location_button(
            p,
            format!("browser-place-{index}"),
            path,
            logical_w,
        ));
    }
    panel = panel.child(p.label("SAMPLE LOCATIONS", 10.5, 760., p.dim).h(18. * u));
    for (index, path) in s
        .browser
        .core
        .preferences()
        .sample_roots
        .iter()
        .cloned()
        .enumerate()
    {
        let remove = path.clone();
        panel = panel.child(
            row()
                .gap(4. * u)
                .h(30. * u)
                .child(location_button(
                    p,
                    format!("browser-root-{index}"),
                    path,
                    logical_w - 36.,
                ))
                .child(
                    p.control(
                        &format!("browser-root-remove-{index}"),
                        "×",
                        28.,
                        false,
                        move |s| {
                            s.browser.core.remove_sample_root(&remove);
                            s.browser.core.start_scan();
                        },
                    )
                    .label("Remove sample location"),
                ),
        );
    }
    panel = panel.child(
        p.control(
            "browser-add-root",
            "Add sample folder…",
            logical_w,
            false,
            |_s| {},
        )
        .on_press(|s: &mut Studio, tx: &mut Tx| {
            let session = s.session_id;
            let entry = s.browser.import.as_ref().map(|e| e.id);
            let options = FileDialogOptions {
                title: "Add sample folder".into(),
                ..Default::default()
            };
            tx.open_folder(options, move |s: &mut Studio, answer, _| match answer {
                _ if session != s.session_id
                    || s.prompt.is_some()
                    || entry != s.browser.import.as_ref().map(|e| e.id) => {}
                Ok(Some(path)) => {
                    import::dismiss(s);
                    s.browser.core.add_sample_root(path.clone());
                    s.browser.core.navigate_to(path);
                    s.browser.core.start_scan();
                    s.browser.mode = Mode::Library;
                }
                Ok(None) => {}
                Err(error) => s.notice = format!("Add sample folder: {error}"),
            });
        }),
    );
    panel = panel.child(
        row()
            .gap(4. * u)
            .h(30. * u)
            .child(
                p.control(
                    "browser-scan",
                    if s.browser.core.is_scanning() {
                        "Scanning…"
                    } else {
                        "Rescan library"
                    },
                    logical_w - 70.,
                    false,
                    |s| s.browser.core.start_scan(),
                )
                .label("Rebuild the incremental sample index"),
            )
            .child(
                p.control("browser-scan-cancel", "Cancel", 62., false, |s| {
                    s.browser.core.cancel_scan()
                })
                .label("Cancel library scan"),
            ),
    );
    if !s.browser.core.preferences().favourites.is_empty() {
        panel = panel.child(p.label("FAVOURITES", 10.5, 760., p.dim).h(18. * u));
        for (index, path) in s
            .browser
            .core
            .preferences()
            .favourites
            .iter()
            .take(20)
            .cloned()
            .enumerate()
        {
            panel = panel.child(location_button(
                p,
                format!("browser-favourite-{index}"),
                path,
                logical_w,
            ));
        }
    }
    if !s.browser.core.preferences().recents.is_empty() {
        panel = panel.child(p.label("RECENTS", 10.5, 760., p.dim).h(18. * u));
        for (index, path) in s
            .browser
            .core
            .preferences()
            .recents
            .iter()
            .take(10)
            .cloned()
            .enumerate()
        {
            panel = panel.child(location_button(
                p,
                format!("browser-recent-{index}"),
                path,
                logical_w,
            ));
        }
    }
    panel
}

fn cycle_sort(key: SortKey) -> SortKey {
    match key {
        SortKey::Name => SortKey::Path,
        SortKey::Path => SortKey::Size,
        SortKey::Size => SortKey::Type,
        SortKey::Type => SortKey::Length,
        SortKey::Length => SortKey::Bpm,
        SortKey::Bpm => SortKey::Name,
    }
}

fn cycle_type(filter: TypeFilter) -> TypeFilter {
    match filter {
        TypeFilter::Any => TypeFilter::Audio,
        TypeFilter::Audio => TypeFilter::Loops,
        TypeFilter::Loops => TypeFilter::OneShots,
        TypeFilter::OneShots => TypeFilter::Midi,
        TypeFilter::Midi => TypeFilter::Projects,
        TypeFilter::Projects => TypeFilter::Any,
    }
}

fn cycle_length(filter: LengthFilter) -> LengthFilter {
    match filter {
        LengthFilter::Any => LengthFilter::UnderTen,
        LengthFilter::UnderTen => LengthFilter::TenToSixty,
        LengthFilter::TenToSixty => LengthFilter::OverSixty,
        LengthFilter::OverSixty => LengthFilter::Unknown,
        LengthFilter::Unknown => LengthFilter::Any,
    }
}

fn cycle_bpm(filter: BpmFilter) -> BpmFilter {
    match filter {
        BpmFilter::Any => BpmFilter::Under100,
        BpmFilter::Under100 => BpmFilter::Mid,
        BpmFilter::Mid => BpmFilter::Over140,
        BpmFilter::Over140 => BpmFilter::Unknown,
        BpmFilter::Unknown => BpmFilter::Any,
    }
}

fn filter_name(filter: TypeFilter) -> &'static str {
    match filter {
        TypeFilter::Any => "All types",
        TypeFilter::Audio => "Audio",
        TypeFilter::Loops => "Loops",
        TypeFilter::OneShots => "One-shots",
        TypeFilter::Midi => "MIDI",
        TypeFilter::Projects => "Projects",
    }
}

fn length_name(filter: LengthFilter) -> &'static str {
    match filter {
        LengthFilter::Any => "Any length",
        LengthFilter::UnderTen => "< 10 s",
        LengthFilter::TenToSixty => "10–60 s",
        LengthFilter::OverSixty => "> 60 s",
        LengthFilter::Unknown => "Unknown length",
    }
}

fn bpm_name(filter: BpmFilter) -> &'static str {
    match filter {
        BpmFilter::Any => "Any BPM",
        BpmFilter::Under100 => "< 100 BPM",
        BpmFilter::Mid => "100–140 BPM",
        BpmFilter::Over140 => "> 140 BPM",
        BpmFilter::Unknown => "Unknown BPM",
    }
}

fn cycle_key_filter(key: &str) -> String {
    const KEYS: [&str; 25] = [
        "", "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B", "Cm", "C#m", "Dm",
        "D#m", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "A#m", "Bm",
    ];
    let index = KEYS
        .iter()
        .position(|candidate| candidate.eq_ignore_ascii_case(key))
        .unwrap_or(0);
    KEYS[(index + 1) % KEYS.len()].to_owned()
}

fn sort_name(key: SortKey) -> &'static str {
    match key {
        SortKey::Name => "Name",
        SortKey::Path => "Path",
        SortKey::Size => "Size",
        SortKey::Type => "Type",
        SortKey::Length => "Length",
        SortKey::Bpm => "BPM",
    }
}

fn row_view(
    s: &Studio,
    p: &Palette,
    row: Row,
    index: usize,
    row_y: f32,
    origin: (f32, f32),
    width: f32,
) -> El {
    let u = p.scale;
    let selected = s.browser.selected_path.as_ref() == Some(&row.path)
        || (s.browser.selected_media.is_some() && s.browser.selected_media == row.media);
    let active = s.browser.active_row == index;
    let text_color = if row.is_dir { p.accent } else { p.ink };
    let name_x = 8. * u;
    let dir_x = width * 0.36;
    let type_x = width * 0.61;
    let size_x = width * 0.70;
    let len_x = width * 0.79;
    let bpm_x = width * 0.87;
    let key_x = width * 0.94;
    let row_height = 32. * u;
    let click = row.clone();
    let double = row.clone();
    let context = row.clone();
    let keyboard = row.clone();
    let mut element = el()
        .key(format!("browser-row-{index}"))
        .size(width, row_height)
        .absolute(0., row_y)
        .radius(3. * u)
        .role("option")
        .label(if row.is_dir {
            format!("Open folder {}", row.name)
        } else {
            format!("Select {}", row.name)
        })
        .focusable(false)
        .focus_selected(selected)
        .position_in_set(index + 1, s.browser.row_count.get())
        .fill(if selected { p.grid } else { p.panel })
        .hover_fill(p.grid.alpha(0.75))
        .pointer_buttons([rune::PointerButton::Secondary])
        .on_drag(|_: &mut Studio, _: &mut rune::Drag, _: &mut rune::Tx| {
            // Right-drag past the click slop suppresses the popup while
            // primary-button in-app file drags keep their existing behavior.
        })
        .on_secondary_press_local(move |s: &mut Studio, point, tx| {
            if context.forge.is_some() {
                return;
            }
            select_context_row(s, &context, index);
            let scroll = s.browser.row_scroll.get();
            ctxmenu::open(
                s,
                ctxmenu::Surface::Browser,
                ctxmenu::Target::Browser {
                    path: context.path.clone(),
                    project: context.media,
                    is_dir: context.is_dir,
                    audio: context.audio(),
                },
                [origin.0 + point.x, origin.1 + row_y - scroll + point.y],
                format!("browser-row-{index}"),
                tx,
            );
        })
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            s.browser.active_row = index;
            select_row(s, &click);
            tx.instant();
        })
        .on_double_press(move |s: &mut Studio, tx: &mut Tx| {
            s.browser.active_row = index;
            if let Some(preset) = double.forge {
                super::browser_forge::apply(s, preset, s.track);
                tx.instant();
            } else if double.audio() {
                import_row(s, &double);
                tx.instant();
            }
        })
        .on_key(move |s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx| {
            if event.key != rune::Key::Enter {
                return false;
            }
            if let Some(preset) = keyboard.forge {
                super::browser_forge::apply(s, preset, s.track);
            } else if keyboard.audio() {
                import_row(s, &keyboard);
            } else {
                return false;
            }
            tx.instant();
            true
        })
        .child(
            p.label(
                format!(
                    "{}{}",
                    if row.is_dir { "▸ " } else { "" },
                    short(&row.name, 34)
                ),
                12.,
                if row.is_dir { 720. } else { 560. },
                text_color,
            )
            .absolute(name_x, 7. * u),
        )
        .child(
            p.label(short(&row.directory, 28), 10.5, 480., p.dim)
                .absolute(dir_x, 9. * u),
        )
        .child(
            p.label(short(&row.extension, 8), 10.5, 560., p.dim)
                .absolute(type_x, 9. * u),
        )
        .child(
            p.label(
                if row.is_dir {
                    "—".into()
                } else if !row.size_label.is_empty() {
                    row.size_label.clone()
                } else {
                    format_size(row.size)
                },
                10.5,
                560.,
                p.dim,
            )
            .absolute(size_x, 9. * u),
        )
        .child(
            p.label(
                if row.length_label.is_empty() {
                    format_duration(row.duration_seconds)
                } else {
                    row.length_label.clone()
                },
                10.5,
                560.,
                p.dim,
            )
            .absolute(len_x, 9. * u),
        )
        .child(
            p.label(
                if !row.bpm_label.is_empty() {
                    row.bpm_label.clone()
                } else {
                    row.bpm.map_or("—".into(), |bpm| format!("{bpm:.0}"))
                },
                10.5,
                560.,
                p.dim,
            )
            .absolute(bpm_x, 9. * u),
        )
        .child(
            p.label(
                row.musical_key.clone().unwrap_or_else(|| "—".into()),
                10.5,
                560.,
                p.dim,
            )
            .absolute(key_x, 9. * u),
        );
    if active {
        element = element.focus_ring_for("browser-rows-viewport", 1., 1., p.accent);
    }
    if let Some(preset) = row.forge {
        element = element.drag_payload(BrowserForgeDrag { preset });
    } else if row.audio() {
        element = element.drag_payload(BrowserFileDrag {
            path: row.path.clone(),
            project: row.media,
        });
    }
    element
}

/// Whether any search text or filter currently narrows the row set — the
/// empty state only offers a reset when there is something to reset.
fn filters_active(s: &Studio) -> bool {
    !s.browser.search.text.trim().is_empty()
        || s.browser.query.type_filter != TypeFilter::Any
        || s.browser.query.length_filter != LengthFilter::Any
        || s.browser.query.bpm_filter != BpmFilter::Any
        || !s.browser.query.key.is_empty()
        || !s.browser.forge_bank.is_empty()
        || !s.browser.forge_genre.is_empty()
        || !s.browser.forge_character.is_empty()
}

fn clear_filters(s: &mut Studio, tx: &mut Tx) {
    s.browser.search = TextEdit::default();
    s.browser.query.type_filter = TypeFilter::Any;
    s.browser.query.length_filter = LengthFilter::Any;
    s.browser.query.bpm_filter = BpmFilter::Any;
    s.browser.query.key.clear();
    s.browser.forge_bank.clear();
    s.browser.forge_genre.clear();
    s.browser.forge_character.clear();
    persist_query(s);
    reset_row_position(s);
    tx.focus("browser-rows-viewport", true);
    tx.instant();
}

/// The empty-list surface. A filtered-to-nothing list explains itself and
/// offers a keyboard-reachable reset that hands focus to the rows, so the
/// first result is one Enter away; a genuinely empty folder says so plainly.
fn empty_rows_notice(s: &Studio, p: &Palette, x: f32, y: f32, w: f32) -> El {
    let u = p.scale;
    if filters_active(s) {
        el().key("browser-empty-filtered")
            .role("group")
            .label("No files match the current search and filters")
            .absolute(x, y)
            .size(w, 60. * u)
            .child(
                p.label(
                    "No files match the current search and filters",
                    11.,
                    560.,
                    p.dim,
                )
                .max_lines(1)
                .truncate()
                .size(w, 16. * u)
                .absolute(0., 0.),
            )
            .child(
                p.control_tx(
                    "browser-clear-filters",
                    "Clear search and filters",
                    160.,
                    false,
                    clear_filters,
                )
                .help("Reset the search text and every filter; focus returns to the first result.")
                .absolute(0., 24. * u),
            )
    } else {
        el().key("browser-empty-plain")
            .role("none")
            .absolute(x, y)
            .size(w, 20. * u)
            .child(
                p.label("No files here", 11., 560., p.dim)
                    .max_lines(1)
                    .absolute(0., 0.),
            )
    }
}

fn rows_viewport(
    s: &Studio,
    p: &Palette,
    total_rows: usize,
    rows: Vec<(usize, Row)>,
    area: (f32, f32, f32, f32),
) -> El {
    let (x, y, width, height) = area;
    let u = p.scale;
    let row_h = 32. * u;
    let total_h = (total_rows as f32 * row_h).max(height);
    let mut content = el().key("browser-row-content").size(width, total_h);
    for (index, row) in rows {
        content = content.child(row_view(
            s,
            p,
            row,
            index,
            index as f32 * row_h,
            (x, y),
            width,
        ));
    }
    let scroll_state = s.browser.row_scroll.clone();
    let mut viewport = el()
        .key("browser-rows-viewport")
        .size(width, height)
        .absolute(x, y)
        .clip_soft(0.)
        .role("listbox")
        .label("Browser files. Arrow keys move through rows; Enter selects or opens; Control+Enter imports audio or applies a Forge preset.")
        .focusable(true)
        .focus_ring(1., 1., p.accent)
        .on_key(rows_key)
        .scroll(ScrollSpec::default())
        .on_scroll_offset(move |pos| scroll_state.set(pos.offset[1]));
    if total_rows > 0 {
        viewport = viewport.active_descendant(format!(
            "browser-row-{}",
            s.browser.active_row.min(total_rows - 1)
        ));
    }
    viewport.child(content)
}

fn draw_waveform(p: &Palette, data: &PreviewData, width: f32, height: f32, position: f64) -> Shape {
    let mut shape = Shape::new();
    shape = shape.rounded_rect([0., 0., width, height], 5. * p.scale, p.bg);
    let elapsed = position.clamp(0., 1.) as f32 * width;
    // Keep progress visible across silence as well as dense peaks.
    if elapsed > 0. {
        shape = shape.rect([0., 0., elapsed, height], p.accent.alpha(0.11));
    }
    let mid = height * 0.5;
    shape = shape.rect([0., mid, width, 1.], p.grid.alpha(0.7));
    let pixels = width.max(1.) as usize;
    let frames = data.audio.frames().max(1) as f64;
    let samples_per_pixel = frames / pixels as f64;
    let level_index = data
        .peaks
        .level_for_samples_per_pixel(samples_per_pixel.max(1.0));
    let level = &data.peaks.levels()[level_index];
    let channels = data.peaks.channels() as usize;
    for x in 0..pixels {
        let sample = x as f64 * samples_per_pixel;
        let pair = (sample / level.samples_per_pair() as f64) as usize;
        let Some((lo, hi)) = (0..channels)
            .filter_map(|channel| level.min_max(channel, pair))
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
        else {
            continue;
        };
        if lo == 0.0 && hi == 0.0 {
            continue;
        }
        let top = mid - hi.clamp(-1.0, 1.0) * (mid - 3.0);
        let bottom = mid - lo.clamp(-1.0, 1.0) * (mid - 3.0);
        let color = if (x as f32) < elapsed {
            p.accent
        } else {
            p.ink.alpha(0.55)
        };
        shape = shape.rect([x as f32, top, 1.0, (bottom - top).max(1.0)], color);
    }
    if data.truncated {
        shape = shape.rect([width - 3., 0., 3., height], p.accent.alpha(0.35));
    }
    let cursor = elapsed.min((width - 1.5).max(0.));
    let cap = (7. * p.scale).min(width);
    let left = (elapsed - cap * 0.5).clamp(0., width - cap);
    shape
        .rect([cursor, 0., 1.5, height], p.ink)
        .rect([left, 0., cap, 3. * p.scale], p.ink)
}

/// Same live controls in the dock and full page. Reserve the fourth button
/// even on the 240-point dock instead of adding another vertical row.
fn clear_preview(s: &mut Studio) {
    s.browser.preview.clear();
    s.browser.project_preview = None;
    s.browser.selected_path = None;
    s.browser.selected_media = None;
    s.browser.selected_forge = None;
}

fn preview_transport(s: &Studio, p: &Palette, width: f32) -> El {
    let u = p.scale;
    let preview = &s.browser.preview;
    let playing = preview.is_playing() || (crate::preview_allowed(s) && preview.playback_pending());
    let normalize = preview.normalize();
    let step = ((width / u - 80.) / 3.).min(66.);
    let label = if normalize {
        "Normalize on"
    } else {
        "Normalize off"
    };
    let help = "Normalize browser previews only · −18 dBFS gated RMS, +6 dB maximum boost, \
                −1 dBFS sample peak. Imports keep their original level.";
    el().size(width, 28. * u)
        .child(
            p.control(
                "browser-play",
                if playing { "Stop" } else { "Play" },
                step - 4.,
                playing,
                |s| s.browser.preview.request_toggle(crate::preview_allowed(s)),
            )
            .absolute(0., 0.),
        )
        .child(
            p.control("browser-loop", "Loop", step - 4., preview.looping(), |s| {
                let enable = !s.browser.preview.looping();
                s.browser.preview.set_looping(enable);
            })
            .absolute(step * u, 0.),
        )
        .child(
            p.control("browser-clear", "Clear", step - 4., false, clear_preview)
                .absolute(2. * step * u, 0.),
        )
        .child(
            p.control(
                "browser-preview-normalize",
                if normalize { "Norm on" } else { "Norm off" },
                width / u - 3. * step,
                normalize,
                |s| {
                    let enabled = !s.browser.preview.normalize();
                    s.browser.preview.set_normalize(enabled);
                },
            )
            .label(format!("Preview only · {label}"))
            .help(help)
            .absolute(3. * step * u, 0.),
        )
}

fn preview_volume(s: &Studio, p: &Palette, width: f32, caption: bool) -> El {
    let u = p.scale;
    let preview = &s.browser.preview;
    let volume = preview.volume();
    let mut label = format!(
        "{} {:.0}%",
        if caption { "Preview volume" } else { "Vol" },
        volume * 100.
    );
    if preview.normalize()
        && let Some(db) = preview.normalization_db()
    {
        label.push_str(&format!(" · {db:+.1} dB"));
    }
    let x = if caption {
        0.
    } else if preview.normalize() {
        126. * u
    } else {
        62. * u
    };
    let y = if caption { 14. * u } else { 0. };
    let slider_w = width - x;
    el().size(width, y + 14. * u)
        .child(
            p.label(label, 10.5, 560., p.dim)
                .max_lines(1)
                .absolute(0., 0.),
        )
        .child(
            el().key("browser-preview-volume")
                .size(slider_w, 14. * u)
                .absolute(x, y)
                .radius(7. * u)
                .fill(p.grid)
                .role("slider")
                .label("Preview volume")
                .focusable(true)
                .on_drag(|s: &mut Studio, drag: &mut rune::Drag, tx: &mut Tx| {
                    s.browser.preview.set_volume(drag.x / drag.w.max(1.));
                    persist_query(s);
                    tx.instant();
                })
                .child(
                    el().size(slider_w * volume, 14. * u)
                        .radius(7. * u)
                        .fill(p.accent),
                ),
        )
}

// Slider and gap (14 + 10), then two button rows (28 + 8 each).
const DOCK_PREVIEW_ACTIONS_H: f32 = 96.;

/// Dock controls must fit the real allocated height; a hidden full page
/// leaves invisible hit targets over the editor below the browser.
fn dock_preview(s: &Studio, p: &Palette, width: f32, height: f32) -> El {
    let u = p.scale;
    let units = height / u;
    let mut panel = el()
        .key("browser-preview-panel")
        .size(width, height)
        .fill(p.bg);
    let forge = s.browser.selected_forge;
    let inner = width - 16. * u;
    let volume_y = height - DOCK_PREVIEW_ACTIONS_H * u;
    let top = volume_y + 24. * u;
    let y = top + 36. * u;
    if let Some(preset) = forge {
        let lane = s.track;
        let owner = s.song.doc().tracks().get(lane);
        let id = owner.map(|t| t.id());
        let target = owner.map_or("No track", |t| t.name());
        let empty = super::browser_forge::needs_notes(s, lane);
        panel = panel
            .child(
                p.control(
                    "browser-apply-preset",
                    if empty {
                        "Open Notes"
                    } else {
                        "Apply to track"
                    },
                    118.,
                    false,
                    move |s| {
                        if s.track != lane
                            || s.song.doc().tracks().get(lane).map(|t| t.id()) != id
                            || s.browser.selected_forge != Some(preset)
                            || super::browser_forge::needs_notes(s, lane) != empty
                        {
                            s.notice = "Forge target changed · choose again".into();
                            return;
                        }
                        super::browser_forge::apply(s, preset, lane);
                    },
                )
                .label(format!("{preset} → {target}"))
                .absolute(8. * u, y),
            )
            .child(
                p.label(
                    short(target, ((width / u - 138.) / 7.).max(4.) as usize),
                    11.,
                    610.,
                    p.dim,
                )
                .absolute(134. * u, y + 7. * u),
            );
    } else {
        for (i, (name, key, target)) in [
            (
                "Arrange",
                "browser-target-arrange",
                ImportDestination::Arrange,
            ),
            (
                "Track",
                "browser-target-track",
                ImportDestination::SelectedTrack,
            ),
            (
                "Sampler",
                "browser-target-sampler",
                ImportDestination::Sampler,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let step = inner / 3.;
            panel = panel.child(
                p.control(
                    key,
                    name,
                    step / u - 4.,
                    s.browser.import_destination == target,
                    move |s| s.browser.import_destination = target,
                )
                .absolute(8. * u + i as f32 * step, y),
            );
        }
    }
    panel = panel
        .child(preview_transport(s, p, inner).absolute(8. * u, top))
        .child(preview_volume(s, p, inner, false).absolute(8. * u, volume_y));
    if volume_y >= 26. * u {
        let title = forge
            .map(str::to_owned)
            .or_else(|| s.browser.preview.selected_path().map(path_name))
            .unwrap_or_else(|| "Preview".into());
        panel = panel.child(
            p.label(title, 12., 700., p.ink)
                .key("browser-dock-preview-title")
                .max_lines(1)
                .elide_middle()
                .size(inner, 16. * u)
                .absolute(8. * u, 5. * u),
        );
    }
    if units >= 156.
        && let Some(data) = s.browser.preview.current()
    {
        let h = height - 130. * u;
        let wave = draw_waveform(p, data, inner, h, s.browser.preview.position_fraction());
        panel = panel.child(
            canvas(wave.view_box(inner, h))
                .help("Click the waveform to seek within the preview.")
                .size(inner, h)
                .absolute(8. * u, 26. * u)
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if let Some(point) = tx.press_point() {
                        s.browser
                            .preview
                            .seek_fraction(f64::from((point.x / inner).clamp(0., 1.)));
                        tx.instant();
                    }
                }),
        );
    }
    panel
}

fn preview_panel(s: &Studio, p: &Palette, x: f32, width: f32, height: f32) -> El {
    // WI-LAYOUT-06: the full browser page anchors the action stack — transport,
    // volume and drop target — to the bottom so the controls can never be
    // clipped or spilled into the editor below, while the waveform takes
    // whatever room remains. Long file names elide to the inner width
    // instead of running across the panel edge.
    let u = p.scale;
    let inner = width - 24. * u;
    let name = s
        .browser
        .selected_forge
        .map(str::to_owned)
        .or_else(|| {
            s.browser
                .preview
                .current()
                .map(|data| path_name(&data.key.path))
        })
        .or_else(|| s.browser.preview.selected_path().map(path_name))
        .unwrap_or_else(|| "No file selected".into());
    let status = match s.browser.preview.status() {
        PreviewStatus::Idle => "Select an audio file or Forge preset".into(),
        PreviewStatus::Loading(progress) if s.browser.selected_forge.is_some() => {
            format!("Rendering Forge preview {:.0}%", progress * 100.)
        }
        PreviewStatus::Loading(progress) => format!("Decoding preview {:.0}%", progress * 100.),
        PreviewStatus::Ready => s
            .browser
            .preview
            .current()
            .map(|data| {
                format!(
                    "{:.1}s · {} Hz · {} ch{}",
                    data.duration_seconds(),
                    data.audio.sample_rate(),
                    data.audio.num_channels(),
                    if data.truncated {
                        " · preview truncated"
                    } else {
                        ""
                    }
                )
            })
            .unwrap_or_else(|| "Ready".into()),
        PreviewStatus::Failed(error) => format!("Preview failed: {}", short(error, 72)),
    };
    let position = s.browser.preview.position_fraction();

    // Bottom-up sticky action chain. Every section y derives from the panel
    // height, so the chain is complete and inside the zone at any height;
    // section captions yield first when the zone runs short. The full browser
    // page gives the panel far more height than the content needs: cap the
    // layout envelope at the natural content height so the chain keeps its
    // canonical position instead of sinking into dead space.
    let layout_h = height.min(376. * u);
    let captions = layout_h >= 150. * u;
    let mut cursor = layout_h - 6. * u;
    cursor -= 28. * u;
    let target_btns_y = cursor;
    cursor -= 2. * u;
    let target_label_y = if captions {
        cursor -= 12. * u;
        Some(cursor)
    } else {
        None
    };
    cursor -= 8. * u;
    cursor -= 14. * u;
    if captions {
        cursor -= 14. * u;
    }
    let volume_y = cursor;
    cursor -= 8. * u;
    cursor -= 28. * u;
    let controls_y = cursor;
    let stack_top = cursor;

    // Top-down header: captions compress out of short zones before the
    // actions do. The waveform fills the gap between header and chain.
    let slim = layout_h < 170. * u;
    let show_name = layout_h >= 116. * u;
    let (name_y, status_y, wave_y) = if slim {
        (6. * u, None, 24. * u)
    } else if layout_h < 330. * u {
        (26. * u, Some(46. * u), 64. * u)
    } else {
        (38. * u, Some(60. * u), 82. * u)
    };
    let wave_room = (stack_top - wave_y - 6. * u).max(0.0);
    let wave_h = wave_room.min(148. * u);
    let show_wave = wave_h >= 20. * u;

    let mut panel = el()
        .key("browser-preview-panel")
        .size(width, height)
        .absolute(x, 0.)
        .fill(p.bg)
        .clip_rounded(0.);
    if !slim {
        panel = panel.child(
            p.label("PREVIEW", 12., 780., p.accent)
                .absolute(12. * u, if layout_h < 330. * u { 8. * u } else { 12. * u }),
        );
    }
    if show_name {
        panel = panel.child(
            p.label(name.as_str(), 13., 680., p.ink)
                .max_lines(1)
                .elide_middle()
                .help_when_truncated(name.clone())
                .size(inner, 18. * u)
                .absolute(12. * u, name_y),
        );
    }
    if let Some(status_y) = status_y {
        panel = panel.child(
            p.label(status.as_str(), 10.5, 520., p.dim)
                .max_lines(1)
                .truncate()
                .size(inner, 14. * u)
                .absolute(12. * u, status_y),
        );
    }
    if show_wave {
        if let Some(data) = s.browser.preview.current() {
            let wave = draw_waveform(p, data, inner, wave_h, position);
            panel = panel.child(
                canvas(wave.view_box(inner, wave_h))
                    .help("Click or drag the waveform to seek within the preview.")
                    .size(inner, wave_h)
                    .absolute(12. * u, wave_y)
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if let Some(point) = tx.press_point() {
                            let fraction = if inner > 0.0 {
                                f64::from((point.x / inner).clamp(0.0, 1.0))
                            } else {
                                0.0
                            };
                            s.browser.preview.seek_fraction(fraction);
                            tx.instant();
                        }
                    })
                    .on_drag(move |s: &mut Studio, drag: &mut rune::Drag, tx: &mut Tx| {
                        let fraction = if drag.w > 0.0 {
                            f64::from((drag.x / drag.w).clamp(0.0, 1.0))
                        } else {
                            0.0
                        };
                        s.browser.preview.seek_fraction(fraction);
                        tx.instant();
                    }),
            );
        } else {
            panel = panel.child(
                el().size(inner, wave_h)
                    .absolute(12. * u, wave_y)
                    .radius(5. * u)
                    .fill(p.panel)
                    .child(
                        p.label("No waveform", 12., 520., p.dim)
                            .absolute(12. * u, wave_h * 0.35),
                    ),
            );
        }
    }
    panel = panel
        .child(preview_transport(s, p, inner).absolute(12. * u, controls_y))
        .child(preview_volume(s, p, inner, captions).absolute(12. * u, volume_y));
    if s.browser.import.is_some() {
        return panel.child(
            p.label("Double-click to import at playhead", 11., 600., p.dim)
                .absolute(12. * u, target_btns_y),
        );
    }
    if let Some(target_label_y) = target_label_y {
        panel = panel.child(
            p.label("DROP / DOUBLE-CLICK TARGET", 10., 720., p.dim)
                .max_lines(1)
                .absolute(12. * u, target_label_y),
        );
    }
    panel = panel
        .child(
            p.control(
                "browser-target-arrange",
                "Arrange",
                70.,
                s.browser.import_destination == ImportDestination::Arrange,
                |s| s.browser.import_destination = ImportDestination::Arrange,
            )
            .absolute(12. * u, target_btns_y),
        )
        .child(
            p.control(
                "browser-target-track",
                "Track",
                58.,
                s.browser.import_destination == ImportDestination::SelectedTrack,
                |s| s.browser.import_destination = ImportDestination::SelectedTrack,
            )
            .absolute(88. * u, target_btns_y),
        )
        .child(
            p.control(
                "browser-target-sampler",
                "Sampler",
                68.,
                s.browser.import_destination == ImportDestination::Sampler,
                |s| s.browser.import_destination = ImportDestination::Sampler,
            )
            .absolute(152. * u, target_btns_y),
        );
    if let Some(preset) = s.browser.selected_forge {
        let track = s.song.doc().tracks().get(s.track);
        let target_id = track.map(|track| track.id());
        let target = track
            .map(|track| track.name().chars().take(18).collect::<String>())
            .unwrap_or_else(|| "No track".into());
        let needs_notes = super::browser_forge::needs_notes(s, s.track);
        let (action, label, hint) = if needs_notes {
            (
                "Open Notes",
                format!("Open Notes on {target} to add MIDI for {preset}"),
                "Empty track: add MIDI notes, then apply the preset.",
            )
        } else {
            (
                "Apply to track",
                format!("Apply Forge preset {preset} to the selected track"),
                "Use a synth pattern or an existing Forge instrument.",
            )
        };
        panel = panel.child(
            el().size(inner + 16. * u, 82. * u)
                .absolute(8. * u, (layout_h - 88. * u).max(0.0))
                .fill(p.bg)
                .child(
                    p.label("APPLY FORGE PRESET", 10., 720., p.dim)
                        .absolute(4. * u, 0.),
                )
                .child(
                    p.control("browser-apply-preset", action, 116., false, move |s| {
                        if s.song.doc().tracks().get(s.track).map(|t| t.id()) != target_id
                            || s.browser.selected_forge != Some(preset)
                            || super::browser_forge::needs_notes(s, s.track) != needs_notes
                        {
                            s.notice =
                                "Forge target changed. Check the track and try again.".into();
                            return;
                        }
                        super::browser_forge::apply(s, preset, s.track);
                    })
                    .label(label)
                    .absolute(4. * u, 22. * u),
                )
                .child(
                    p.label(format!("Target: {}", short(&target, 20)), 10.5, 520., p.dim)
                        .absolute(128. * u, 30. * u),
                )
                .child(p.label(hint, 9.5, 480., p.dim).absolute(4. * u, 58. * u)),
        );
    }
    if let Some(error) = s.browser.preview.playback_error() {
        panel = panel.child(
            p.label(
                format!("Playback: {}", short(error, 58)),
                10.5,
                560.,
                p.accent,
            )
            .max_lines(1)
            .truncate()
            .size(inner, 14. * u)
            .absolute(12. * u, controls_y - 16. * u),
        );
    }
    panel
}

// Escape can also leave the Browser page or cancel an import. Tab leaves
// text entry without changing the current page, including in the dock.
const SEARCH_HELP: &str = if cfg!(target_os = "macos") {
    "Press Tab to leave search, then Cmd+K in the main window to open commands."
} else {
    "Press Tab to leave search, then Ctrl+K in the main window to open commands."
};

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    if let Some(entry) = &s.browser.import {
        let bar = 68. * p.scale;
        return el()
            .size(w, h)
            .on_key_preview(|s: &mut Studio, ev, tx| {
                if ev.key != rune::Key::Escape || s.prompt.is_some() || s.menus.is_open() {
                    return false;
                }
                s.switch(crate::Page::Arrange);
                tx.focus_window("studio-main");
                tx.instant();
                true
            })
            .child(import::bar(s, entry, p, w))
            .child(contents(s, p, w, (h - bar).max(1.)).absolute(0., bar));
    }
    contents(s, p, w, h)
}

fn contents(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    if s.browser.user_presets.open {
        return user_presets::view(s, p, w, h);
    }
    let u = p.scale;
    let sidebar_w = 238. * u;
    let preview_w = (334. * u).min((w * 0.34).max(280. * u));
    let list_x = sidebar_w + 10. * u;
    let list_w = (w - list_x - preview_w - 12. * u).max(280. * u);
    let preview_x = list_x + list_w + 8. * u;
    let rows_y = 142. * u;
    let rows_h = (h - rows_y - 14. * u).max(32. * u);
    let row_h = 32. * u;
    s.browser.row_height.set(row_h);
    let visible_rows = (rows_h / row_h).ceil().max(1.) as usize + 2;
    let first_row = (s.browser.row_scroll.get() / row_h).floor().max(0.) as usize;
    let (total_rows, rows) = collect_rows_window(s, first_row, visible_rows);
    s.browser.row_count.set(total_rows);
    s.browser.row_viewport.set(rows_h);
    let mut tree = el()
        .key("production-browser")
        .size(w, h)
        .fill(p.panel)
        .child(sidebar(s, p, sidebar_w, h))
        .child(
            p.control("browser-up", "Up", 42., false, |s| {
                s.browser.mode = Mode::Files;
                s.browser.core.navigate_up();
                reset_row_position(s);
            })
            .absolute(list_x, 8. * u),
        )
        .child(
            p.control("browser-refresh", "↻", 38., false, |s| {
                s.browser.core.refresh()
            })
            .label("Refresh current folder")
            .absolute(list_x + 46. * u, 8. * u),
        );
    let favoured = favourite_target(s).is_some_and(|path| s.browser.core.is_favourite(path));
    tree = tree.child(
        p.control(
            "browser-favourite",
            "Fav",
            42.,
            favoured,
            toggle_selected_favourite,
        )
        .label("Toggle favourite for the selected file or current folder")
        .absolute(list_x + 88. * u, 8. * u),
    );
    let (omitted, segments) = breadcrumb_segments(s.browser.core.current_folder());
    let mut crumb_x = list_x + 132. * u;
    if omitted {
        tree = tree.child(p.label("…", 12., 700., p.dim).absolute(crumb_x, 16. * u));
        crumb_x += 18. * u;
    }
    for (index, path) in segments.into_iter().enumerate() {
        let width = breadcrumb_width(&path);
        if crumb_x + width * u > list_x + list_w {
            break;
        }
        tree = tree.child(
            location_button(p, format!("browser-breadcrumb-{index}"), path, width)
                .absolute(crumb_x, 8. * u),
        );
        crumb_x += (width + 4.) * u;
    }
    tree = tree.child(
        text_input(&s.browser.search, TextStyle::new(13. * u, 500.))
            .key("browser-search")
            .label("Search browser files")
            .help(SEARCH_HELP)
            .single_line()
            .placeholder("Search name, path, BPM or key", p.dim)
            .size(list_w, 34. * u)
            .padding(8. * u)
            .color(p.ink)
            .fill(p.bg)
            .radius(4. * u)
            .focus_ring(1., 1., p.accent)
            .on_edit(|s: &mut Studio| &mut s.browser.search)
            .on_input_change(|s: &mut Studio, _| reset_row_position(s))
            .absolute(list_x, 48. * u),
    );
    let filter_y = 90. * u;
    tree = tree
        .child(
            p.control(
                "browser-sort",
                &format!("Sort: {}", sort_name(s.browser.query.sort)),
                108.,
                false,
                |s| {
                    s.browser.query.sort = cycle_sort(s.browser.query.sort);
                    persist_query(s);
                },
            )
            .absolute(list_x, filter_y),
        )
        .child(
            p.control(
                "browser-sort-dir",
                if s.browser.query.ascending {
                    "↑"
                } else {
                    "↓"
                },
                34.,
                false,
                |s| {
                    s.browser.query.ascending = !s.browser.query.ascending;
                    persist_query(s);
                },
            )
            .absolute(list_x + 114. * u, filter_y),
        );
    if s.browser.mode == Mode::Forge {
        tree = tree
            .child(
                p.control(
                    "browser-forge-bank-filter",
                    &format!(
                        "Bank: {}",
                        if s.browser.forge_bank.is_empty() {
                            "Any"
                        } else {
                            s.browser.forge_bank.as_str()
                        }
                    ),
                    118.,
                    false,
                    |s| {
                        s.browser.forge_bank = super::browser_forge::cycle_option(
                            &super::browser_forge::banks(),
                            &s.browser.forge_bank,
                        );
                        s.browser.row_scroll.set(0.0);
                        s.browser.polled_row = 0;
                    },
                )
                .absolute(list_x + 154. * u, filter_y),
            )
            .child(
                p.control(
                    "browser-forge-genre-filter",
                    &format!(
                        "Genre: {}",
                        if s.browser.forge_genre.is_empty() {
                            "Any"
                        } else {
                            s.browser.forge_genre.as_str()
                        }
                    ),
                    118.,
                    false,
                    |s| {
                        s.browser.forge_genre = super::browser_forge::cycle_option(
                            &super::browser_forge::genres(),
                            &s.browser.forge_genre,
                        );
                        s.browser.row_scroll.set(0.0);
                        s.browser.polled_row = 0;
                    },
                )
                .absolute(list_x + 278. * u, filter_y),
            )
            .child(
                p.control(
                    "browser-forge-character-filter",
                    &format!(
                        "Character: {}",
                        if s.browser.forge_character.is_empty() {
                            "Any"
                        } else {
                            s.browser.forge_character.as_str()
                        }
                    ),
                    132.,
                    false,
                    |s| {
                        s.browser.forge_character = super::browser_forge::cycle_option(
                            &super::browser_forge::characters(),
                            &s.browser.forge_character,
                        );
                        s.browser.row_scroll.set(0.0);
                        s.browser.polled_row = 0;
                    },
                )
                .absolute(list_x + 402. * u, filter_y),
            )
            .child(
                p.control(
                    "browser-key-filter",
                    &format!(
                        "Key: {}",
                        if s.browser.query.key.is_empty() {
                            "Any"
                        } else {
                            s.browser.query.key.as_str()
                        }
                    ),
                    76.,
                    false,
                    |s| {
                        s.browser.query.key = cycle_key_filter(&s.browser.query.key);
                        persist_query(s);
                        s.browser.row_scroll.set(0.0);
                        s.browser.polled_row = 0;
                    },
                )
                .absolute(list_x + 540. * u, filter_y),
            );
    } else {
        tree = tree
            .child(
                p.control(
                    "browser-type-filter",
                    filter_name(s.browser.query.type_filter),
                    88.,
                    false,
                    |s| {
                        s.browser.query.type_filter = cycle_type(s.browser.query.type_filter);
                        persist_query(s);
                    },
                )
                .absolute(list_x + 154. * u, filter_y),
            )
            .child(
                p.control(
                    "browser-length-filter",
                    length_name(s.browser.query.length_filter),
                    88.,
                    false,
                    |s| {
                        s.browser.query.length_filter = cycle_length(s.browser.query.length_filter);
                        persist_query(s);
                    },
                )
                .absolute(list_x + 248. * u, filter_y),
            )
            .child(
                p.control(
                    "browser-bpm-filter",
                    bpm_name(s.browser.query.bpm_filter),
                    82.,
                    false,
                    |s| {
                        s.browser.query.bpm_filter = cycle_bpm(s.browser.query.bpm_filter);
                        persist_query(s);
                    },
                )
                .absolute(list_x + 342. * u, filter_y),
            )
            .child(
                p.control(
                    "browser-key-filter",
                    &format!(
                        "Key: {}",
                        if s.browser.query.key.is_empty() {
                            "Any"
                        } else {
                            s.browser.query.key.as_str()
                        }
                    ),
                    76.,
                    false,
                    |s| {
                        s.browser.query.key = cycle_key_filter(&s.browser.query.key);
                        persist_query(s);
                        s.browser.row_scroll.set(0.0);
                        s.browser.polled_row = 0;
                    },
                )
                .absolute(list_x + 430. * u, filter_y),
            );
    }
    let x_name = list_x + 8. * u;
    let x_dir = list_x + list_w * 0.36;
    let x_type = list_x + list_w * 0.61;
    let x_size = list_x + list_w * 0.70;
    let x_len = list_x + list_w * 0.79;
    let x_bpm = list_x + list_w * 0.87;
    let x_key = list_x + list_w * 0.94;
    let header_y = 124. * u;
    let forge_headers = s.browser.mode == Mode::Forge;
    for (x, title) in [
        (x_name, "NAME"),
        (x_dir, if forge_headers { "BANK" } else { "LOCATION" }),
        (x_type, if forge_headers { "GENRE" } else { "TYPE" }),
        (x_size, if forge_headers { "CHARACTER" } else { "SIZE" }),
        (x_len, if forge_headers { "RATE" } else { "LEN" }),
        (x_bpm, if forge_headers { "MACRO" } else { "BPM" }),
        (x_key, "KEY"),
    ] {
        tree = tree.child(p.label(title, 9.5, 760., p.dim).absolute(x, header_y));
    }
    let status = if s.browser.mode == Mode::Forge {
        format!("{} Forge factory presets", total_rows)
    } else {
        match s.browser.core.scan_status() {
            ScanStatus::Idle => match s.browser.mode {
                Mode::Library => format!("{} indexed files", total_rows),
                Mode::Project => format!("{} project media files", total_rows),
                Mode::Forge => format!("{} Forge factory presets", total_rows),
                Mode::Files => format!("{} entries", total_rows),
            },
            ScanStatus::Running { files, entries } => {
                format!("Scanning: {files} files / {entries} entries")
            }
            ScanStatus::Ready {
                files,
                entries,
                partial,
                errors,
            } => format!(
                "Indexed {files} files / {entries} entries{}{}",
                if *partial { " / partial" } else { "" },
                if errors.is_empty() {
                    String::new()
                } else {
                    format!(" / {} unreadable", errors.len())
                }
            ),
            ScanStatus::Cancelled => "Scan cancelled".into(),
        }
    };
    tree = tree
        .child(
            p.label(short(&status, 78), 10.5, 560., p.dim)
                .absolute(list_x, h - 12. * u),
        )
        .child(rows_viewport(
            s,
            p,
            total_rows,
            rows,
            (list_x, rows_y, list_w, rows_h),
        ))
        .child(preview_panel(s, p, preview_x, preview_w, h));
    if total_rows == 0 {
        tree = tree.child(empty_rows_notice(
            s,
            p,
            list_x + 8. * u,
            rows_y + 8. * u,
            (list_w - 16. * u).max(120. * u),
        ));
    }
    tree = tree.child(ctxmenu::overlay(
        s,
        p,
        ctxmenu::Surface::Browser,
        "production-browser",
        (w, h),
        browser_entries,
        browser_execute,
    ));
    tree
}

/// Compact vertical-stack browser for the left dock of the unified window.
///
/// The full-page browser spreads horizontally (sidebar / list columns /
/// preview panel); the dock compresses to a single column: navigation and
/// mode controls on top, search, two compact filter rows, the virtualized
/// file list, and the preview panel pinned to the bottom edge. Drag-to-
/// arrange, double-click import, audition, and search semantics are shared
/// with the full page because the same row-selection and preview machinery
/// backs both layouts.
pub fn dock_view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let row_h = 34. * u;
    s.browser.row_height.set(row_h);
    // Space allocation at short heights. The chrome compresses first; then
    // the rows list — the dock's primary surface — keeps one interactive row
    // and the preview zone takes what remains, hiding entirely rather than
    // clipping its controls when even the compressed chain cannot fit.
    let compact_chrome = h < 320. * u;
    let rows_y = if compact_chrome { 104. * u } else { 168. * u };
    let wants_preview = s.browser.selected_forge.is_some()
        || s.browser.selected_path.is_some()
        || s.browser.preview.current().is_some();
    let after_rows = h - rows_y - 18. * u - row_h;
    let preview_h = if wants_preview && after_rows >= DOCK_PREVIEW_ACTIONS_H * u {
        (232. * u).min(after_rows)
    } else {
        0.0
    };
    let rows_h = (h - rows_y - preview_h - 18. * u).max(0.0);
    let visible_rows = (rows_h / row_h).ceil().max(1.) as usize + 2;
    let first_row = (s.browser.row_scroll.get() / row_h).floor().max(0.) as usize;
    let (total_rows, rows) = collect_rows_window(s, first_row, visible_rows);
    s.browser.row_count.set(total_rows);
    s.browser.row_viewport.set(rows_h);
    let list_w = w - 4. * u;

    let mut tree = el()
        .key("browser-dock")
        .size(w, h)
        .fill(p.panel)
        .child(
            el().key("browser-dock-divider")
                .size(1., h)
                .fill(p.dim)
                .absolute(w - 1., 0.)
                .a11y_hidden(),
        )
        .child(
            p.control("browser-up", "Up", 34., false, |s| {
                s.browser.mode = Mode::Files;
                s.browser.core.navigate_up();
                reset_row_position(s);
            })
            .absolute(8. * u, 6. * u),
        )
        .child(
            p.control("browser-refresh", "↻", 30., false, |s| {
                s.browser.core.refresh()
            })
            .label("Refresh current folder")
            .absolute(46. * u, 6. * u),
        );
    let favoured = favourite_target(s).is_some_and(|path| s.browser.core.is_favourite(path));
    tree = tree.child(
        p.control(
            "browser-favourite",
            "Fav",
            40.,
            favoured,
            toggle_selected_favourite,
        )
        .label("Toggle favourite for the selected file or current folder")
        .absolute(80. * u, 6. * u),
    );
    let step = (w / u - 12.) / 4.;
    for (i, (mode, name)) in [
        (Mode::Files, "Files"),
        (Mode::Library, "Library"),
        (Mode::Project, "Project"),
        (Mode::Forge, "Forge"),
    ]
    .into_iter()
    .enumerate()
    {
        tree = tree.child(
            mode_button(p, mode, s.browser.mode, name, step - 3.)
                .absolute((8. + step * i as f32) * u, 38. * u),
        );
    }
    tree = tree
        .child(
            p.control("browser-dock-float", "❏", 30., false, |_| {})
                .on_press(|s: &mut Studio, tx: &mut Tx| {
                    super::float::float(s, super::float::Panel::Browser, tx);
                })
                .label("Detach the browser into its own window")
                .absolute(w - 112. * u, 6. * u),
        )
        .child(
            p.control("browser-dock-zoom", "⤢", 30., false, |s| {
                s.switch(super::Page::Browser)
            })
            .label("Open the browser as a full page")
            .absolute(w - 76. * u, 6. * u),
        )
        .child(
            p.control("browser-dock-close", "×", 30., false, |s| {
                s.layout.browser_open = false;
                s.layout.mark();
            })
            .label("Close the browser panel  ·  Ctrl+7 reopens it")
            .absolute(w - 40. * u, 6. * u),
        );
    if w / u >= 290. {
        let folder = display_path(s.browser.core.current_folder());
        tree = tree.child(
            p.label(
                short(&folder, ((w / u - 240.) / 7.) as usize),
                10.,
                560.,
                p.dim,
            )
            .key("browser-dock-location")
            .absolute(124. * u, 14. * u)
            .help(folder),
        );
    }
    tree = tree.child(
        text_input(&s.browser.search, TextStyle::new(12.5 * u, 500.))
            .key("browser-search")
            .label("Search browser files")
            .help(SEARCH_HELP)
            .single_line()
            .placeholder("Search name, BPM or key", p.dim)
            .size(w - 16. * u, 30. * u)
            .padding(7. * u)
            .color(p.ink)
            .fill(p.bg)
            .radius(4. * u)
            .focus_ring(1., 1., p.accent)
            .on_edit(|s: &mut Studio| &mut s.browser.search)
            .on_input_change(|s: &mut Studio, _| reset_row_position(s))
            .absolute(8. * u, 70. * u),
    );
    // Two compact filter rows. Short docks cannot afford them beside the
    // rows and the preview: they yield first and return when the dock grows.
    let fy1 = 106. * u;
    let fy2 = 136. * u;
    if !compact_chrome {
        tree = tree
            .child(
                p.control(
                    "browser-sort",
                    &format!("Sort: {}", sort_name(s.browser.query.sort)),
                    100.,
                    false,
                    |s| {
                        s.browser.query.sort = cycle_sort(s.browser.query.sort);
                        persist_query(s);
                    },
                )
                .absolute(8. * u, fy1),
            )
            .child(
                p.control(
                    "browser-sort-dir",
                    if s.browser.query.ascending {
                        "↑"
                    } else {
                        "↓"
                    },
                    30.,
                    false,
                    |s| {
                        s.browser.query.ascending = !s.browser.query.ascending;
                        persist_query(s);
                    },
                )
                .absolute(112. * u, fy1),
            );
        if s.browser.mode == Mode::Forge {
            tree = tree
                .child(
                    p.control(
                        "browser-forge-bank-filter",
                        &if s.browser.forge_bank.is_empty() {
                            "Bank: Any".into()
                        } else {
                            format!("Bank: {}", s.browser.forge_bank)
                        },
                        100.,
                        false,
                        |s| {
                            s.browser.forge_bank = super::browser_forge::cycle_option(
                                &super::browser_forge::banks(),
                                &s.browser.forge_bank,
                            );
                            s.browser.row_scroll.set(0.0);
                            s.browser.polled_row = 0;
                        },
                    )
                    .absolute(146. * u, fy1),
                )
                .child(
                    p.control(
                        "browser-forge-genre-filter",
                        &if s.browser.forge_genre.is_empty() {
                            "Genre: Any".into()
                        } else {
                            format!("Genre: {}", s.browser.forge_genre)
                        },
                        96.,
                        false,
                        |s| {
                            s.browser.forge_genre = super::browser_forge::cycle_option(
                                &super::browser_forge::genres(),
                                &s.browser.forge_genre,
                            );
                            s.browser.row_scroll.set(0.0);
                            s.browser.polled_row = 0;
                        },
                    )
                    .absolute(8. * u, fy2),
                )
                .child(
                    p.control(
                        "browser-forge-character-filter",
                        &if s.browser.forge_character.is_empty() {
                            "Char: Any".into()
                        } else {
                            format!("Char: {}", s.browser.forge_character)
                        },
                        100.,
                        false,
                        |s| {
                            s.browser.forge_character = super::browser_forge::cycle_option(
                                &super::browser_forge::characters(),
                                &s.browser.forge_character,
                            );
                            s.browser.row_scroll.set(0.0);
                            s.browser.polled_row = 0;
                        },
                    )
                    .absolute(108. * u, fy2),
                )
                .child(
                    p.control(
                        "browser-key-filter",
                        &format!(
                            "Key: {}",
                            if s.browser.query.key.is_empty() {
                                "Any"
                            } else {
                                s.browser.query.key.as_str()
                            }
                        ),
                        64.,
                        false,
                        |s| {
                            s.browser.query.key = cycle_key_filter(&s.browser.query.key);
                            persist_query(s);
                            s.browser.row_scroll.set(0.0);
                            s.browser.polled_row = 0;
                        },
                    )
                    .absolute(212. * u, fy2),
                );
        } else {
            tree = tree
                .child(
                    p.control(
                        "browser-type-filter",
                        filter_name(s.browser.query.type_filter),
                        76.,
                        false,
                        |s| {
                            s.browser.query.type_filter = cycle_type(s.browser.query.type_filter);
                            persist_query(s);
                        },
                    )
                    .absolute(146. * u, fy1),
                )
                .child(
                    p.control(
                        "browser-length-filter",
                        length_name(s.browser.query.length_filter),
                        76.,
                        false,
                        |s| {
                            s.browser.query.length_filter =
                                cycle_length(s.browser.query.length_filter);
                            persist_query(s);
                        },
                    )
                    .absolute(8. * u, fy2),
                )
                .child(
                    p.control(
                        "browser-bpm-filter",
                        bpm_name(s.browser.query.bpm_filter),
                        72.,
                        false,
                        |s| {
                            s.browser.query.bpm_filter = cycle_bpm(s.browser.query.bpm_filter);
                            persist_query(s);
                        },
                    )
                    .absolute(88. * u, fy2),
                )
                .child(
                    p.control(
                        "browser-key-filter",
                        &format!(
                            "Key: {}",
                            if s.browser.query.key.is_empty() {
                                "Any"
                            } else {
                                s.browser.query.key.as_str()
                            }
                        ),
                        64.,
                        false,
                        |s| {
                            s.browser.query.key = cycle_key_filter(&s.browser.query.key);
                            persist_query(s);
                            s.browser.row_scroll.set(0.0);
                            s.browser.polled_row = 0;
                        },
                    )
                    .absolute(164. * u, fy2),
                );
        }
    }
    // Rows.
    let total_h = (total_rows as f32 * row_h).max(rows_h);
    let mut content = el().key("browser-row-content").size(list_w, total_h);
    for (index, row) in rows {
        content = content.child(compact_row_view(
            s,
            p,
            row,
            index,
            index as f32 * row_h,
            (2. * u, rows_y),
            list_w,
        ));
    }
    let scroll_state = s.browser.row_scroll.clone();
    let mut viewport = el()
        .key("browser-rows-viewport")
        .size(list_w, rows_h)
        .absolute(2. * u, rows_y)
        .clip_soft(0.)
        .role("listbox")
        .label("Browser files. Arrow keys move through rows; Enter selects or opens; Control+Enter imports audio or applies a Forge preset.")
        .focusable(true)
        .focus_ring(1., 1., p.accent)
        .on_key(rows_key)
        .scroll(ScrollSpec::default())
        .on_scroll_offset(move |pos| scroll_state.set(pos.offset[1]));
    if total_rows > 0 {
        viewport = viewport.active_descendant(format!(
            "browser-row-{}",
            s.browser.active_row.min(total_rows - 1)
        ));
    }
    tree = tree.child(viewport.child(content));
    if total_rows == 0 {
        tree = tree.child(empty_rows_notice(
            s,
            p,
            10. * u,
            rows_y + 8. * u,
            (list_w - 16. * u).max(120. * u),
        ));
    }
    // Status line tucked above the preview.
    let status = if s.browser.mode == Mode::Forge {
        format!("{} Forge factory presets", total_rows)
    } else {
        match s.browser.core.scan_status() {
            ScanStatus::Idle => match s.browser.mode {
                Mode::Library => format!("{} indexed files", total_rows),
                Mode::Project => format!("{} project media files", total_rows),
                Mode::Forge => format!("{} Forge factory presets", total_rows),
                Mode::Files => format!("{} entries", total_rows),
            },
            ScanStatus::Running { files, entries } => {
                format!("Scanning: {files} files / {entries} entries")
            }
            ScanStatus::Ready {
                files,
                entries,
                partial,
                errors,
            } => format!(
                "Indexed {files} files / {entries} entries{}{}",
                if *partial { " / partial" } else { "" },
                if errors.is_empty() {
                    String::new()
                } else {
                    format!(" / {} unreadable", errors.len())
                }
            ),
            ScanStatus::Cancelled => "Scan cancelled".into(),
        }
    };
    tree = tree.child(
        p.label(short(&status, 40), 10., 560., p.dim)
            .key("browser-dock-status")
            .absolute(8. * u, h - preview_h - 15. * u),
    );
    if preview_h > 0.0 {
        tree = tree.child(
            el().key("browser-dock-preview")
                .size(w, preview_h)
                .absolute(0., h - preview_h)
                .child(dock_preview(s, p, w, preview_h)),
        );
    }
    tree = tree.child(ctxmenu::overlay(
        s,
        p,
        ctxmenu::Surface::Browser,
        "browser-dock",
        (w, h),
        browser_entries,
        browser_execute,
    ));
    tree
}

/// Single-line compact row: name, then BPM/key/size trailing meta. The
/// interaction contract (click select, double-click import, drag payload,
/// accessibility labels) matches the full-width rows exactly.
fn compact_row_view(
    s: &Studio,
    p: &Palette,
    row: Row,
    index: usize,
    row_y: f32,
    origin: (f32, f32),
    width: f32,
) -> El {
    let u = p.scale;
    let selected = s.browser.selected_path.as_ref() == Some(&row.path)
        || (s.browser.selected_media.is_some() && s.browser.selected_media == row.media);
    let active = s.browser.active_row == index;
    let text_color = if row.is_dir { p.accent } else { p.ink };
    let row_height = 34. * u;
    let click = row.clone();
    let double = row.clone();
    let context = row.clone();
    let keyboard = row.clone();
    let meta = if row.is_dir {
        "folder".to_owned()
    } else {
        let mut parts = vec![if row.size_label.is_empty() {
            format_size(row.size)
        } else {
            row.size_label.clone()
        }];
        if let Some(bpm) = row.bpm {
            parts.push(format!("{bpm:.0}"));
        }
        if let Some(key) = &row.musical_key {
            parts.push(key.clone());
        }
        parts.join(" · ")
    };
    let meta_w = (meta.len() as f32 * 5.6 + 10.) * u;
    let name_chars = (((width - meta_w - 20. * u) / u) as usize / 6).max(8);
    let mut element = el()
        .key(format!("browser-row-{index}"))
        .size(width, row_height)
        .absolute(0., row_y)
        .radius(3. * u)
        .role("option")
        .label(if row.is_dir {
            format!("Open folder {}", row.name)
        } else {
            format!("Select {}", row.name)
        })
        .focusable(false)
        .focus_selected(selected)
        .position_in_set(index + 1, s.browser.row_count.get())
        .fill(if selected { p.grid } else { p.panel })
        .hover_fill(p.grid.alpha(0.75))
        .pointer_buttons([rune::PointerButton::Secondary])
        .on_drag(|_: &mut Studio, _: &mut rune::Drag, _: &mut rune::Tx| {
            // Right-drag past the click slop suppresses the popup while
            // primary-button in-app file drags keep their existing behavior.
        })
        .on_secondary_press_local(move |s: &mut Studio, point, tx| {
            if context.forge.is_some() {
                return;
            }
            select_context_row(s, &context, index);
            let scroll = s.browser.row_scroll.get();
            ctxmenu::open(
                s,
                ctxmenu::Surface::Browser,
                ctxmenu::Target::Browser {
                    path: context.path.clone(),
                    project: context.media,
                    is_dir: context.is_dir,
                    audio: context.audio(),
                },
                [origin.0 + point.x, origin.1 + row_y - scroll + point.y],
                format!("browser-row-{index}"),
                tx,
            );
        })
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            s.browser.active_row = index;
            select_row(s, &click);
            tx.instant();
        })
        .on_double_press(move |s: &mut Studio, tx: &mut Tx| {
            s.browser.active_row = index;
            if let Some(preset) = double.forge {
                super::browser_forge::apply(s, preset, s.track);
                tx.instant();
            } else if double.audio() {
                import_row(s, &double);
                tx.instant();
            }
        })
        .on_key(move |s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx| {
            if event.key != rune::Key::Enter {
                return false;
            }
            if let Some(preset) = keyboard.forge {
                super::browser_forge::apply(s, preset, s.track);
            } else if keyboard.audio() {
                import_row(s, &keyboard);
            } else {
                return false;
            }
            tx.instant();
            true
        })
        .child(
            p.label(
                format!(
                    "{}{}",
                    if row.is_dir { "▸ " } else { "" },
                    short(&row.name, name_chars)
                ),
                11.5,
                if row.is_dir { 720. } else { 560. },
                text_color,
            )
            .absolute(8. * u, 9. * u),
        )
        .child(
            p.label(meta, 9.5, 520., p.dim)
                .absolute((width - meta_w - 4. * u).max(width * 0.5), 11. * u),
        );
    if active {
        element = element.focus_ring_for("browser-rows-viewport", 1., 1., p.accent);
    }
    if let Some(preset) = row.forge {
        element = element.drag_payload(BrowserForgeDrag { preset });
    } else if row.audio() {
        element = element.drag_payload(BrowserFileDrag {
            path: row.path.clone(),
            project: row.media,
        });
    }
    element
}

#[cfg(test)]
pub(super) fn search_edit(s: &Studio) -> &TextEdit {
    &s.browser.search
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn isolated_runtime() -> anyhow::Result<(Runtime<Studio>, PathBuf)> {
        isolated_at((1280., 720.))
    }

    fn delayed_project_preview_after_loss(fault: bool) -> anyhow::Result<()> {
        let (mut rt, _dir) = isolated_runtime()?;
        let s = &mut rt.state;
        let mut tx = rune::Tx::default();
        let mut info = s.song.ctl.telemetry();
        assert!(info.null_audio && !s.lost);
        // Keep the real controller silent. Only the Studio mirror represents
        // the output that was available when the musician selected the row.
        s.null = false;
        s.null_explicit = false;
        let row = row_at(s, 0).expect("project audio");
        assert!(row.media.is_some());
        select_row(s, &row);
        assert!(s.browser.preview.is_busy() && s.browser.preview.playback_pending());

        // Publish loss before collecting the result, even if the worker has
        // already finished. No scheduler timing is needed to force this order.
        info.device_lost = !fault;
        info.status.fault_reset = fault;
        crate::publish_transport(s, info, false, &mut tx);
        assert!(s.lost && !s.null);
        assert!(!s.browser.preview.playback_pending());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.browser.preview.is_busy() {
            assert!(std::time::Instant::now() < deadline, "preview timed out");
            poll(s, &mut tx);
            std::thread::yield_now();
        }
        assert!(s.browser.preview.current().is_some());
        assert!(!s.browser.preview.is_playing() && !s.browser.preview.playback_pending());
        assert!(s.browser.preview.playback_error().is_none());

        // Recovery alone must not rearm the preview. A new Play request is
        // deferred until the primary poll, where silent telemetry still wins.
        s.lost = false;
        assert!(crate::preview_allowed(s));
        poll(s, &mut tx);
        assert!(!s.browser.preview.playback_pending());
        s.browser.preview.request_toggle(crate::preview_allowed(s));
        assert!(s.browser.preview.playback_pending() && !s.browser.preview.is_playing());
        crate::poll(s, 0.016, &mut tx);
        assert!(!s.browser.preview.playback_pending() && !s.browser.preview.is_playing());
        assert!(s.browser.preview.playback_error().is_none());
        Ok(())
    }

    #[test]
    fn hardware_apply_and_retry_retire_browser_playback_intent() -> anyhow::Result<()> {
        for button in ["output-apply", "output-retry"] {
            let (mut rt, _dir) = isolated_runtime()?;
            rt.frame(0.016);
            rt.update(|s, _| {
                s.switch(crate::Page::Settings);
                s.null = false;
                s.null_explicit = false;
                // Keep the controller silent; model a successful real driver
                // replacement without opening the host's default device.
                s.settings.test_output = Some(|request| {
                    assert!(request.is_some());
                    Ok(false)
                });
            });
            rt.frame(0.016);
            let row = row_at(&rt.state, 0).expect("project audio");
            select_row(&mut rt.state, &row);
            assert!(rt.state.browser.preview.playback_pending());
            rt.click(button);
            rt.frame(0.016);
            let s = &mut rt.state;
            assert!(crate::preview_allowed(s));
            assert!(!s.browser.preview.playback_pending(), "{button}");

            // Let the real decode finish after the switch. A playable buffer
            // must survive without starting on the replacement device.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while s.browser.preview.is_busy() {
                assert!(std::time::Instant::now() < deadline, "preview timed out");
                s.browser.preview.poll();
                std::thread::yield_now();
            }
            assert!(s.browser.preview.current().is_some());
            assert!(!s.browser.preview.playback_pending());
            commit_preview(s, &mut Tx::default(), true);
            assert!(!s.browser.preview.is_playing());
            assert!(s.browser.preview.playback_error().is_none());
            s.browser.preview.request_toggle(crate::preview_allowed(s));
            assert!(s.browser.preview.playback_pending());

            // A failed Apply leaves the old audible output and intent intact.
            s.settings.test_output = Some(|_| anyhow::bail!("device unavailable"));
            rt.click("output-apply");
            rt.frame(0.016);
            assert!(rt.state.notice.starts_with("Output unchanged:"));
            assert!(rt.state.browser.preview.playback_pending());
        }
        Ok(())
    }

    #[test]
    fn delayed_project_preview_stays_stopped_after_output_loss() -> anyhow::Result<()> {
        delayed_project_preview_after_loss(false)
    }

    #[test]
    fn delayed_project_preview_stays_stopped_after_fault_reset() -> anyhow::Result<()> {
        delayed_project_preview_after_loss(true)
    }

    #[test]
    fn moved_project_preview_ignores_replacement_at_original_path() -> anyhow::Result<()> {
        check_moved_preview(false)
    }

    #[test]
    fn recovered_project_preview_uses_verified_relative_and_absolute_fallback() -> anyhow::Result<()>
    {
        check_moved_preview(true)
    }

    fn recording(path: &Path, amplitude: i16) -> anyhow::Result<()> {
        let mut wav = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for i in 0..4800 {
            wav.write_sample(if i % 96 < 48 { amplitude } else { -amplitude })?;
        }
        wav.finalize()?;
        Ok(())
    }

    fn check_moved_preview(recovered: bool) -> anyhow::Result<()> {
        use rizzdaw_rune::controller::recovery::{Recovery, recent_offers};
        use std::fs;
        use std::time::{Duration, Instant};

        fn settle(studio: &mut Studio) {
            let preview = &mut studio.browser.preview;
            let deadline = Instant::now() + Duration::from_secs(10);
            while preview.is_busy() {
                assert!(Instant::now() < deadline, "preview timed out");
                preview.poll();
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        struct Folder(PathBuf);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = Folder(
            std::env::temp_dir().join(format!("rune-preview-{}", rizz_core::ProjectId::new())),
        );
        let original = root.0.join("Original");
        let moved = root.0.join("Moved");
        fs::create_dir_all(&original)?;
        let take = original.join("take.wav");
        recording(&take, 8192)?;
        let (media, expected) = {
            let source = crate::Controller::create(&original.join("Song.rizz"))?;
            let mut ctl = crate::Controller::open(&source, true)?;
            let track = ctl.project().tracks()[0].id();
            ctl.import_audio(&take, track, 0)?;
            let media = ctl.project().tracks()[0].clips()[0].media();
            let expected = ctl.native_audio(media).unwrap();
            if recovered {
                let mut recovery = Recovery::default();
                assert!(recovery.snapshot(&ctl)?);
                let deadline = Instant::now() + Duration::from_secs(10);
                while recovery.next_wake().is_some() {
                    assert!(Instant::now() < deadline, "checkpoint timed out");
                    recovery.tick_result(&ctl)?;
                    std::thread::sleep(Duration::from_millis(2));
                }
            } else {
                ctl.save_as_verified(&original.join("Mix.rizz"))?.unwrap();
            }
            (media, expected)
        };
        fs::rename(&original, &moved)?;
        fs::create_dir(&original)?;
        // Same name, format and length, but opposite polarity.
        recording(&take, -8192)?;
        let source = if recovered {
            recent_offers(&[moved.join("Song.rizz")])
                .pop()
                .expect("moved checkpoint")
                .checkpoint
        } else {
            moved.join("Mix.rizz")
        };
        let mut studio = Studio::new(crate::Score::load(&source, true)?);
        studio.null = true;
        studio.browser = State::new(&root.0);
        studio.browser.mode = Mode::Project;
        assert!(
            studio.song.ctl.native_audio(media).unwrap() == expected,
            "arrangement must resolve the moved take"
        );
        let row = row_at(&studio, 0).unwrap();
        assert_eq!(row.media.map(|source| source.media), Some(media));
        select_row(&mut studio, &row);
        assert!(favourite_target(&studio).is_none());
        settle(&mut studio);
        let data = studio
            .browser
            .preview
            .current()
            .expect("project preview must decode");
        assert!(
            data.audio == expected,
            "Browser must audition the moved take, not the replacement at its old absolute path"
        );
        let relative = moved.join("take.wav");
        assert_eq!(
            favourite_target(&studio).unwrap().canonicalize()?,
            relative.canonicalize()?
        );
        if recovered {
            fs::copy(&relative, &take)?;
            recording(&relative, -8192)?;
            select_row(&mut studio, &row);
            settle(&mut studio);
            assert!(studio.browser.preview.current().unwrap().audio == expected);
            assert_eq!(
                favourite_target(&studio).unwrap().canonicalize()?,
                take.canonicalize()?
            );
            // The row still displays the relative hint. Import must independently
            // resolve the same fallback rather than trusting that hint.
            start_row_import(
                &mut studio,
                &row.path,
                row.media,
                None,
                0,
                ImportDestination::Arrange,
            );
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match studio.song.ctl.poll_browser_import() {
                    BrowserImportPoll::Finished(result) => {
                        let done = result.map_err(anyhow::Error::msg)?;
                        assert_eq!(done.path.canonicalize()?, take.canonicalize()?);
                        break;
                    }
                    BrowserImportPoll::None => anyhow::bail!("{}", studio.notice),
                    BrowserImportPoll::Running => {
                        assert!(Instant::now() < deadline, "import timed out");
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            }
            recording(&take, -8192)?;
            select_row(&mut studio, &row);
            settle(&mut studio);
            assert!(studio.browser.preview.current().is_none());
            assert!(favourite_target(&studio).is_none());
            assert!(!studio.browser.preview.playback_pending());
        }
        Ok(())
    }

    #[test]
    fn user_bank_import_filter_and_apply_survive_a_removed_folder() -> anyhow::Result<()> {
        use rizz_engine::forge_live::{self, RecipeStateClass};
        use std::time::{Duration, Instant};
        let (mut rt, root) = isolated_at((1920., 1080.))?;
        let folder = root.join("My sounds");
        std::fs::create_dir(&folder)?;
        for name in ["Brass", "Reed"] {
            let patch =
                serde_json::json!({"version":1,"preset":name,"set":{"osc1.pos":0.2}}).to_string();
            let session = forge_live::encode_session_state(
                &patch,
                forge_live::patch_parameters(&patch),
                RecipeStateClass::Exact,
            )?;
            std::fs::write(folder.join(format!("{name}.json")), session)?;
        }
        let source = crate::Controller::create(&root.join("Bank Session.rizz"))?;
        rt.state.song = crate::Score::load(&source, true)?;
        let id = rt.state.song.ctl.add_forge_track("Wobble 1/8T")?;
        rt.state.song.reindex();
        let index = rt
            .state
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == id)
            .unwrap();
        rt.state.select_track(index);
        rt.state.switch(crate::Page::Browser);
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        rt.click("browser-user-bank");
        rt.frame(0.016);
        rt.click("user-preset-path");
        key(&mut rt, rune::Key::Text(folder.to_str().unwrap().into()));
        rt.click("user-preset-import");
        let start = Instant::now();
        while rt.find("user-preset-apply-1").is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "{}",
                rt.state.notice
            );
            rt.frame(0.016);
            std::thread::yield_now();
        }
        rt.click("user-preset-pin-1");
        rt.click("user-preset-favourites");
        rt.frame(0.016);
        assert!(rt.find("user-preset-apply-0").is_none());
        std::fs::remove_dir_all(&folder)?;
        let before = rt.state.song.doc().clone();
        rt.click("user-preset-apply-1");
        rt.frame(0.016);
        let track = rt.state.song.doc().track(id).unwrap();
        let slot = track.native_instrument().unwrap();
        assert_eq!(
            rizzdaw_rune::controller::forge::patch_preset(&slot.patch_json).as_deref(),
            Some("Reed"),
            "{}",
            rt.state.notice
        );
        assert_eq!(track.clips(), before.track(id).unwrap().clips());
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        drop(rt);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    fn isolated_at(size: (f32, f32)) -> anyhow::Result<(Runtime<Studio>, PathBuf)> {
        let song_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = crate::Score::load(&song_path, true)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let config = std::env::temp_dir().join(format!(
            "rizzdaw-browser-menu-test-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&config)?;
        Ok((browser_runtime(song, &config, size), config))
    }

    fn browser_runtime(song: crate::Score, config: &Path, size: (f32, f32)) -> Runtime<Studio> {
        let mut studio = Studio::new(song);
        studio.browser = State::new(config);
        studio.browser.mode = Mode::Project;
        Runtime::new(studio, crate::view, size, Env::new(true, 1.))
    }

    fn right_click(rt: &mut Runtime<Studio>, key: &str) {
        let (x, y) = rt.find(key).expect("browser row is visible");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.016);
    }

    fn focused_key(rt: &Runtime<Studio>) -> Option<String> {
        let tree = rt.accessibility_tree();
        tree.nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .and_then(|(_, node)| node.author_id().map(str::to_owned))
    }

    fn key(rt: &mut Runtime<Studio>, key: rune::Key) {
        let event = rune::KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn pump_files(rt: &mut Runtime<Studio>) {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow")
            .canonicalize()
            .expect("fixture folder");
        rt.state.browser.mode = Mode::Files;
        rt.state.browser.core.navigate_to(folder.clone());
        rt.state.page = crate::Page::Browser;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if rt.state.browser.core.poll() {
                rt.invalidate();
            }
            rt.frame(0.016);
            assert_eq!(rt.state.browser.core.current_folder(), folder);
            let status = rt.state.browser.core.list_status().clone();
            if status == ListStatus::Ready && rt.find("browser-row-0").is_some() {
                break;
            }
            assert!(
                !matches!(status, ListStatus::Failed(_)) && std::time::Instant::now() < deadline,
                "fixture rows did not mount: {status:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(rt.find("browser-row-0").is_some(), "filesystem rows render");
        // Other tests may have created sibling directories. Files is
        // virtualized, so the WAV need not exist in the initial element tree.
        let target = (0..rt.state.browser.row_count.get())
            .find(|&i| row_at(&rt.state, i).is_some_and(|r| r.path == folder.join("break.wav")))
            .expect("fixture listing includes break.wav");
        rt.update(|s, tx| move_row_focus(s, tx, target));
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.find(&format!("browser-row-{target}")).is_some());
    }

    fn drain_import(rt: &mut Runtime<Studio>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while rt.state.song.ctl.browser_import_active() {
            assert!(std::time::Instant::now() < deadline, "{}", rt.state.notice);
            rt.update(|s, tx| {
                poll(s, tx);
            });
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        rt.frame(0.016);
    }

    fn recording_with_browser(dir: &Path, wav: &Path) -> anyhow::Result<Runtime<Studio>> {
        recording(wav, 8192)?;
        let path = crate::Controller::create(&dir.join("Direct.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio = song.doc().tracks()[0].id();
        song.ctl.import_audio(wav, audio, 0)?;
        let owner = song.ctl.add_live_forge_track("Ballast")?;
        song.reindex();
        let mut s = Studio::new(song);
        s.paths.local = dir.join("profile");
        s.browser = State::new(dir);
        s.browser.mode = Mode::Project;
        s.layout = Default::default();
        s.layout.browser_open = true;
        s.ui_zoom = 1.;
        s.select_track(1);
        assert_eq!(s.song.doc().tracks()[s.track].id(), owner);
        assert!(s.null && !crate::preview_allowed(&s));
        let size = (1440., 900.);
        let mut rt =
            crate::studio_input(rune::AppSpec::without_init("Studio", size, crate::view), s)
                .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        rt.click("arrange-midi-take");
        rt.frame(0.25);
        assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
        key(&mut rt, rune::Key::Text("a".into()));
        assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);
        Ok(rt)
    }

    #[test]
    fn direct_take_blocks_browser_rows_files_and_choosers_until_keep() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let wav = dir.path().join("source.wav");
        let mut rt = recording_with_browser(dir.path(), &wav)?;
        let before = rt.state.song.doc().clone();
        let revision = rt.state.song.ctl.document_revision();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        for live in [true, false] {
            assert!(rt.state.performance_take.active());
            assert_eq!(rt.state.performance_take.recording(), live);
            rt.update(|s, tx| {
                s.notice.clear();
                tx.focus("browser-rows-viewport", true);
            });
            rt.frame(0.016);
            let mut enter = rune::KeyEvent::from(rune::Key::Enter);
            enter.mods.ctrl = true;
            enter.mods.cmd = true;
            rt.key(enter.clone());
            rt.key_up(enter);
            rt.frame(0.016);
            assert!(rt.state.notice.contains("MIDI take"), "{}", rt.state.notice);
            assert!(!rt.state.song.ctl.browser_import_active());
            start_file_import(&mut rt.state, &wav, None, 0, ImportDestination::Arrange);
            assert!(!rt.state.song.ctl.browser_import_active());
            rt.update(import::open);
            rt.update(import::native);
            assert!(rt.state.browser.import.is_none() && rt.file_dialog().is_none());
            assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.document_revision(), revision);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            if live {
                rt.click("arrange-midi-stop");
                rt.frame(0.25);
            }
        }
        rt.click("arrange-midi-keep");
        rt.frame(0.25);
        assert!(!rt.state.performance_take.active(), "{}", rt.state.notice);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert_eq!(
            crate::Controller::midi_grid(rt.state.selected().unwrap())?
                .notes
                .len(),
            1
        );
        Ok(())
    }

    #[test]
    fn direct_take_retires_late_browser_import_and_releases_slot_for_retry() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let wav = dir.path().join("source.wav");
        let mut rt = recording_with_browser(dir.path(), &wav)?;
        let before = rt.state.song.doc().clone();
        let revision = rt.state.song.ctl.document_revision();
        for live in [true, false] {
            if !live {
                rt.click("arrange-midi-stop");
                rt.frame(0.25);
            }
            assert!(rt.state.performance_take.active());
            assert_eq!(rt.state.performance_take.recording(), live);
            // Bypass both admission guards to model a job already handed to
            // the worker. One poll must retire even a still-running decode.
            rt.state
                .song
                .ctl
                .start_browser_import(&wav, None, 0, None)?;
            rt.update(|s, tx| assert!(poll(s, tx)));
            assert!(!rt.state.song.ctl.browser_import_active());
            assert!(rt.state.notice.contains("Import cancelled"));
            assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.document_revision(), revision);
        }
        rt.click("arrange-midi-keep");
        rt.frame(0.25);
        assert!(!rt.state.performance_take.active(), "{}", rt.state.notice);
        start_file_import(&mut rt.state, &wav, None, 0, ImportDestination::Arrange);
        assert!(
            rt.state.song.ctl.browser_import_active(),
            "{}",
            rt.state.notice
        );
        drain_import(&mut rt);
        assert_eq!(
            rt.state.song.doc().tracks().len(),
            before.tracks().len() + 1
        );
        Ok(())
    }

    #[test]
    fn portal_free_import_at_playhead_is_one_undoable_edit() -> anyhow::Result<()> {
        let (mut rt, config) = isolated_runtime()?;
        let source = rt.state.song.ctl.source().to_owned();
        let audio = config.join("Drum loop 曲.WAV");
        std::fs::copy(source.with_file_name("break.wav"), &audio)?;
        let doc = rt.state.song.doc().clone();
        rt.state.track = 1;
        rt.state.position = 19_200;
        rt.on_key = Some(crate::studio_key);
        rt.frame(0.);
        if cfg!(target_os = "linux") {
            key(&mut rt, rune::Key::Command('i'));
        } else {
            rt.update(import::open);
        }
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.file_dialog().is_none());
        assert_eq!(rt.state.browser.mode, Mode::Files);
        assert_eq!(rt.presented_focus_key(), Some("import-path"));
        key(&mut rt, rune::Key::Text(audio.to_str().unwrap().into()));
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        key(&mut rt, rune::Key::Enter);
        assert!(
            rt.state.song.ctl.browser_import_active(),
            "{}",
            rt.state.notice
        );
        drain_import(&mut rt);
        assert!(rt.state.page == crate::Page::Arrange, "{}", rt.state.notice);
        assert_eq!(rt.state.track, 1);
        assert_eq!(rt.state.selected().unwrap().start().get(), 19_200);
        assert_eq!(rt.state.song.doc().tracks().len(), doc.tracks().len());
        assert_eq!(
            rt.state.song.doc().tracks()[1].clips().len(),
            doc.tracks()[1].clips().len() + 1
        );
        assert_eq!(rt.state.song.ctl.source(), source);
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        std::fs::remove_file(audio)?;
        Ok(())
    }

    #[test]
    fn portal_free_import_chooser_error_retries_with_files_row() -> anyhow::Result<()> {
        let (mut rt, config) = isolated_runtime()?;
        let doc = rt.state.song.doc().clone();
        rt.frame(0.);
        // Rune rejects a competing chooser via the same error callback as a
        // missing portal. A real Cancel is tested separately below.
        rt.update(|_, tx| tx.open_folder(Default::default(), |_: &mut Studio, _, _| {}));
        rt.update(import::native);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.state.notice.contains("Chooser unavailable"),
            "{}",
            rt.state.notice
        );
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        for (path, hint) in [
            (PathBuf::from("relative.wav"), "full local"),
            (rt.state.song.ctl.source().to_owned(), "WAV, FLAC or MP3"),
        ] {
            import::select(&mut rt.state, Some(&path));
            rt.click("confirm-import");
            rt.frame(0.016);
            assert!(rt.state.notice.contains(hint), "{}", rt.state.notice);
            assert!(!rt.state.song.ctl.browser_import_active());
        }
        let bad = config.join("broken.wav");
        std::fs::write(&bad, b"not audio")?;
        import::select(&mut rt.state, Some(&bad));
        rt.click("confirm-import");
        drain_import(&mut rt);
        assert!(
            rt.state.notice.contains("Import failed"),
            "{}",
            rt.state.notice
        );
        assert!(rt.find("import-path").is_some());
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        std::fs::remove_file(bad)?;

        pump_files(&mut rt);
        let row = rt
            .elements()
            .into_iter()
            .find(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("browser-row-"))
                    && element
                        .label
                        .as_deref()
                        .is_some_and(|label| label.ends_with("break.wav"))
            })
            .and_then(|e| e.key)
            .expect("fixture WAV");
        rt.state.browser.preview.set_normalize(true);
        rt.state.browser.preview.set_volume(0.0);
        rt.click(&row);
        rt.frame(0.016);
        assert!(!rt.state.song.ctl.browser_import_active());
        let expected = rt.state.song.ctl.source().with_file_name("break.wav");
        let expected = expected.canonicalize()?;
        assert_eq!(rt.state.browser.selected_path.as_ref(), Some(&expected));
        rt.click("confirm-import");
        drain_import(&mut rt);
        assert_eq!(rt.state.selected().unwrap().gain_db().get(), 0.0);
        let media = rt.state.selected().unwrap().media();
        assert_eq!(
            Path::new(rt.state.song.doc().media()[&media].path_absolute()),
            expected
        );
        assert_eq!(rt.state.song.doc().tracks().len(), doc.tracks().len());
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips().len(),
            doc.tracks()[0].clips().len() + 1,
            "{}",
            rt.state.notice
        );
        Ok(())
    }

    #[test]
    fn portal_free_import_favourite_replaces_cancelled_chooser_path() -> anyhow::Result<()> {
        let (mut rt, _config) = isolated_at((1920., 1200.))?;
        let source = rt.state.song.ctl.source();
        let first = source.with_file_name("break.wav").canonicalize()?;
        let favourite = source.with_file_name("sub.wav").canonicalize()?;
        let before = rt.state.song.doc().clone();
        rt.state.browser.core.toggle_favourite(favourite.clone());
        rt.frame(0.);
        rt.update(import::open);
        rt.frame(0.016);
        rt.click("import-path");
        rt.paste(first.to_str().unwrap());
        rt.frame(0.016);
        rt.click("import-native");
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        assert!(rt.state.notice.contains("cancelled"));
        assert!(!rt.state.song.ctl.browser_import_active());
        rt.click("browser-favourite-0");
        rt.frame(0.016);
        assert_eq!(rt.state.browser.selected_path.as_ref(), Some(&favourite));
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("confirm-import");
        drain_import(&mut rt);
        let media = rt.state.selected().unwrap().media();
        assert_eq!(
            Path::new(rt.state.song.doc().media()[&media].path_absolute()),
            favourite
        );
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn portal_free_import_cancel_and_stale_results_leave_project_intact() -> anyhow::Result<()> {
        let (mut rt, _config) = isolated_runtime()?;
        let doc = rt.state.song.doc().clone();
        let audio = rt.state.song.ctl.source().with_file_name("break.wav");
        let revision = rt.state.song.ctl.document_revision();
        rt.frame(0.);
        rt.update(import::native);
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        assert!(rt.state.browser.import.is_none());
        assert!(rt.state.notice.contains("cancelled"));
        rt.update(import::open);
        rt.frame(0.016);
        rt.click("import-native");
        // Another window can change the Files selection without changing
        // the session, target track, entry identity or document revision.
        let newer = audio.with_file_name("sub.wav");
        rt.update(|s, _| import::select(s, Some(&newer)));
        rt.resolve_file_dialog(Some(audio.clone())).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.song.ctl.browser_import_active());
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        rt.click("import-native");
        rt.state.switch(crate::Page::Arrange);
        rt.resolve_file_dialog(Some(audio.clone())).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.song.ctl.browser_import_active());
        for cancel in ["escape", "button", "library", "retarget"] {
            rt.update(import::open);
            rt.frame(0.016);
            import::select(&mut rt.state, Some(&audio));
            rt.click("confirm-import");
            rt.frame(0.016);
            assert!(
                rt.state.song.ctl.browser_import_active(),
                "{}",
                rt.state.notice
            );
            match cancel {
                "escape" => key(&mut rt, rune::Key::Escape),
                "button" => {
                    rt.click("cancel-import");
                }
                "library" => rt.state.browser.mode = Mode::Library,
                _ => rt.state.track = 1,
            }
            rt.update(|s, tx| {
                poll(s, tx);
            });
            rt.frame(0.016);
            assert!(rt.state.browser.import.is_none(), "{cancel}");
            assert!(!rt.state.song.ctl.browser_import_active());
            assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
            assert_eq!(revision, rt.state.song.ctl.document_revision());
        }
        Ok(())
    }

    #[test]
    fn dock_forge_actions_are_above_the_editor_and_hit_the_selected_track() -> anyhow::Result<()> {
        let (dir, song) = crate::forge::staged_afterglow()?;
        let mut rt = browser_runtime(song, dir.path(), (1920., 1080.));
        let track = rt.state.song.ctl.add_forge_track("Gold Finch")?;
        rt.state.song.reindex();
        let lane = rt
            .state
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        rt.state.select_clip(lane, 0);
        rt.state.layout.browser_open = true;
        rt.state.layout.float_browser = false;
        rt.state.layout.bottom_open = true;
        rt.state.switch(crate::Page::Arrange);
        rt.frame(0.);
        rt.click("browser-mode-Forge");
        assert!(rt.state.browser.mode == Mode::Forge);
        rt.state.browser.selected_forge = Some("Ballast");
        rt.invalidate();
        rt.frame(0.02);
        let (_, y) = rt.find("browser-preview-panel").expect("compact preview");
        let (_, play) = rt.find("browser-play").expect("transport");
        let (x, apply) = rt.find("browser-apply-preset").expect("apply");
        let [px, py, pw, ph] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("browser-preview-panel"))
            .unwrap()
            .rect;
        assert!(
            play < apply && y < apply && py <= play && apply < py + ph && x >= px && x < px + pw
        );
        let before = rt.state.song.doc().track(track).unwrap().clips()[0].id();
        rt.pointer_down(x, apply);
        rt.pointer_up(x, apply);
        rt.frame(0.016);
        let after = rt.state.song.doc().track(track).unwrap();
        assert!(
            after
                .native_instrument()
                .unwrap()
                .patch_json
                .contains("Ballast"),
            "{}",
            rt.state.notice
        );
        assert_eq!(before, after.clips()[0].id());
        assert!(!rt.state.song.ctl.forge_edit_active());
        Ok(())
    }

    #[test]
    fn browser_rows_form_one_listbox_stop_with_roving_activation() -> anyhow::Result<()> {
        let (mut rt, _config) = isolated_runtime()?;
        pump_files(&mut rt);
        let (row_key, index) = rt
            .elements()
            .into_iter()
            .find_map(|element| {
                let key = element.key?;
                (key.starts_with("browser-row-")
                    && element
                        .label
                        .as_deref()
                        .is_some_and(|label| label.ends_with(".wav")))
                .then(|| {
                    let index = key
                        .trim_start_matches("browser-row-")
                        .parse::<usize>()
                        .unwrap_or(0);
                    (key, index)
                })
            })
            .expect("fixture folder contains a visible WAV row");
        let row = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(row_key.as_str()))
            .expect("row element");
        assert_eq!(row.role, "option");
        assert!(!row.focusable, "rows are not independent tab stops");
        assert!(
            rt.elements()
                .into_iter()
                .any(
                    |element| element.key.as_deref() == Some("browser-rows-viewport")
                        && element.focusable
                )
        );

        rt.click(&row_key);
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("browser-rows-viewport"));
        assert_eq!(rt.state.browser.active_row, index);
        let expected = row_at(&rt.state, index).map(|row| row.path);
        rt.state.browser.selected_path = None;
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.browser.selected_path, expected);

        key(&mut rt, rune::Key::Home);
        assert_eq!(rt.state.browser.active_row, 0);
        key(&mut rt, rune::Key::Down);
        assert_eq!(
            rt.state.browser.active_row,
            (rt.state.browser.row_count.get() - 1).min(1)
        );
        assert_eq!(focused_key(&rt).as_deref(), Some("browser-rows-viewport"));
        Ok(())
    }

    #[test]
    fn browser_context_menu_opens_and_import_selection_executes() -> anyhow::Result<()> {
        let (mut rt, _config) = isolated_runtime()?;
        // Import execution needs a real absolute filesystem path. Project media
        // rows expose the document's stored path verbatim (relative in the
        // example fixture), so use the Files mode against the fixture folder.
        pump_files(&mut rt);
        let row_key = rt
            .elements()
            .into_iter()
            .find(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("browser-row-"))
                    && element
                        .label
                        .as_deref()
                        .is_some_and(|label| label.ends_with(".wav"))
            })
            .and_then(|element| element.key)
            .expect("fixture folder contains a visible WAV row");
        let clips = rt.state.song.doc().tracks()[rt.state.track].clips().len();
        rt.state
            .browser
            .preview
            .select_with_output("superseded.wav", 0, 0, false);
        right_click(&mut rt, &row_key);
        assert!(rt.state.browser.preview.selected_path().is_none());
        assert!(!rt.state.browser.preview.playback_pending());
        assert!(rt.find("ctx-menu-popup").is_some(), "browser menu opens");
        for key in [
            "ctx-browser-import-selected",
            "ctx-browser-import-new",
            "ctx-browser-preview",
            "ctx-browser-favourite",
            "ctx-browser-reveal",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        let preview = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("ctx-browser-preview"))
            .expect("preview item exists");
        assert_eq!(preview.role, "menuitemcheckbox");

        rt.click("ctx-browser-import-selected");
        rt.frame(0.016);
        drain_import(&mut rt);
        assert!(
            rt.find("ctx-menu-popup").is_none(),
            "activation closes the menu"
        );
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips().len(),
            clips + 1,
            "import at playhead uses the existing import command: {}",
            rt.state.notice
        );
        assert!(matches!(rt.state.page, crate::Page::Arrange));
        Ok(())
    }

    #[test]
    fn forge_filter_keeps_selection_and_control_enter_preserves_live_midi() -> anyhow::Result<()> {
        let (dir, song) = crate::forge::staged_afterglow()?;
        let mut rt = browser_runtime(song, dir.path(), (1280., 720.));
        let s = &mut rt.state;
        let track = s.song.ctl.add_forge_track("Gold Finch")?;
        s.song.reindex();
        let lane = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        s.select_track(lane);
        s.switch(crate::Page::Browser);
        s.browser.mode = Mode::Forge;
        let before = s.song.doc().clone();
        let (_, rows) = collect_rows_window(s, 0, rizz_dsp::forge::presets::ALL.len());
        let (_, ballast) = rows
            .iter()
            .find(|(_, r)| r.forge == Some("Ballast"))
            .unwrap();
        select_row(s, ballast);
        s.browser.search.text = "Ballast".into();
        rt.frame(0.016);
        assert!(rt.state.browser.selection_membership.borrow().1);
        rt.update(|_, tx| tx.focus("browser-rows-viewport", true));
        rt.frame(0.016);
        let mut enter = rune::KeyEvent::from(rune::Key::Enter);
        enter.mods.ctrl = true;
        enter.mods.cmd = true;
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        let owner = rt.state.song.doc().track(track).unwrap();
        assert!(
            owner
                .native_instrument()
                .unwrap()
                .patch_json
                .contains("Ballast"),
            "{}",
            rt.state.notice
        );
        assert!(std::sync::Arc::ptr_eq(
            &owner.clips()[0],
            &before.track(track).unwrap().clips()[0]
        ));
        assert!(!rt.state.song.ctl.forge_edit_active());
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(rt.state.song.doc(), &before));
        Ok(())
    }

    #[test]
    fn forge_empty_track_opens_notes_then_assigns_in_one_undo_step() -> anyhow::Result<()> {
        use rizzdaw_rune::controller::forge::{live_midi, patch_preset};
        use std::sync::Arc;

        struct Folder(PathBuf);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = Folder(std::env::temp_dir().join(format!(
            "rune-browser-forge-{}",
            rizz_core::ProjectId::new()
        )));
        std::fs::create_dir(&dir.0)?;
        let source = crate::Controller::create(&dir.0.join("Song.rizz"))?;
        let mut studio = Studio::new(crate::Score::load(&source, true)?);
        studio.browser = State::new(&dir.0);
        studio.browser.mode = Mode::Forge;
        studio.browser.search.text = "Ballast".into();
        studio.page = crate::Page::Browser;
        let mut rt = Runtime::new(studio, crate::view, (1280., 720.), Env::new(true, 1.));
        let original = rt.state.song.doc().clone();
        rt.frame(0.);
        rt.click("browser-row-0");
        rt.frame(0.016);
        rt.click("browser-apply-preset");
        rt.frame(0.016);
        assert!(rt.state.page == crate::Page::Notes);
        assert_eq!(rt.state.browser.selected_forge, Some("Ballast"));
        for step in ["Audio 1", "+ MIDI at end", "Ballast", "Apply to track"] {
            assert!(rt.state.notice.contains(step), "{}", rt.state.notice);
        }
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        assert!(!rt.state.song.ctl.forge_edit_active());
        assert!(!rt.state.song.ctl.undo_stack().is_dirty());

        rt.click("notes-new");
        let clip = rt.state.song.doc().tracks()[0].clips()[0].clone();
        rt.state.song.ctl.add_note(&clip, 0, 36, 96)?;
        let pattern = rt.state.song.doc().clone();
        rt.state.switch(crate::Page::Browser);
        rt.invalidate();
        rt.frame(0.016);
        rt.click("browser-apply-preset");
        assert!(!rt.state.song.ctl.forge_edit_active());
        let owner = &rt.state.song.doc().tracks()[0];
        assert!(live_midi(owner), "{}", rt.state.notice);
        assert!(Arc::ptr_eq(
            &owner.clips()[0],
            &pattern.tracks()[0].clips()[0]
        ));
        assert_eq!(rt.state.song.doc().media(), pattern.media());
        let slot = rt.state.song.doc().tracks()[0].native_instrument().unwrap();
        assert_eq!(patch_preset(&slot.patch_json).as_deref(), Some("Ballast"));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&pattern, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn forge_empty_drop_targets_only_the_requested_unlocked_lane() -> anyhow::Result<()> {
        let (mut rt, _config) = isolated_runtime()?;
        let s = &mut rt.state;
        let id = s.song.ctl.add_track("Bass")?;
        let lane = s.song.doc().tracks().len() - 1;
        assert_eq!(s.song.doc().tracks()[lane].id(), id);
        s.select_track(0);
        s.switch(crate::Page::Arrange);
        s.song.ctl.set_track_locked(id, true)?;
        crate::browser_forge::apply_drop(s, "Ballast", Some(lane));
        assert!(s.notice.contains("Unlock Bass"));
        assert!(s.page == crate::Page::Arrange);
        assert_eq!(s.track, 0);
        s.song.ctl.set_track_locked(id, false)?;
        let before = s.song.doc().clone();
        crate::browser_forge::apply_drop(s, "Ballast", Some(lane));
        assert!(s.page == crate::Page::Notes);
        assert_eq!(s.track, lane);
        assert!(s.notice.contains("Bass"));
        assert!(!s.song.ctl.forge_edit_active());
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
        Ok(())
    }

    #[test]
    fn forge_mode_lists_factory_presets_and_selects_real_audition() -> anyhow::Result<()> {
        let (mut rt, _config) = isolated_runtime()?;
        rt.state.browser.mode = Mode::Forge;
        rt.state.page = crate::Page::Browser;
        rt.frame(0.);
        assert!(rt.find("browser-row-0").is_some(), "Forge rows render");
        assert!(rt.find("browser-forge-bank-filter").is_some());
        assert!(rt.find("browser-forge-genre-filter").is_some());
        assert!(rt.find("browser-forge-character-filter").is_some());

        let volume = rt.state.browser.preview.volume();
        assert!(!rt.state.browser.preview.normalize());
        rt.click("browser-preview-normalize");
        rt.frame(0.016);
        assert!(rt.state.browser.preview.normalize());
        assert_eq!(rt.state.browser.preview.volume(), volume);

        rt.click("browser-forge-bank-filter");
        rt.frame(0.016);
        assert!(
            !rt.state.browser.forge_bank.is_empty(),
            "bank filter cycles through real preset metadata"
        );
        rt.click("browser-forge-bank-filter");
        rt.frame(0.016);
        rt.click("browser-row-0");
        rt.frame(0.016);
        assert!(rt.state.browser.selected_forge.is_some());
        assert!(rt.find("browser-apply-preset").is_some());
        assert!(rt.state.browser.preview.is_busy());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while rt.state.browser.preview.is_busy() && std::time::Instant::now() < deadline {
            rt.state.browser.preview.poll();
            rt.frame(0.016);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            rt.state.browser.preview.status(),
            &rizzdaw_rune::controller::browser_preview::PreviewStatus::Ready,
            "factory preset audition renders offline"
        );

        let (x, y) = rt.find("browser-row-0").expect("Forge row still exists");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.016);
        assert!(
            rt.find("ctx-menu-popup").is_none(),
            "factory rows do not offer file operations"
        );
        rt.pointer_down(x, y);
        rt.pointer_move(x + 22., y + 2.);
        assert!(
            rt.is_app_dragging(),
            "factory rows carry a typed drag payload"
        );
        rt.cancel_pointer();
        rt.frame(0.016);
        Ok(())
    }

    #[test]
    fn browser_context_menu_favourite_toggles_and_light_dismisses() -> anyhow::Result<()> {
        let (mut rt, _config) = isolated_runtime()?;
        rt.state.page = crate::Page::Browser;
        rt.frame(0.);
        right_click(&mut rt, "browser-row-0");
        assert!(rt.find("ctx-menu-popup").is_some());
        assert!(rt.state.browser.selected_path.is_some());
        assert!(rt.find("ctx-browser-location-pending").is_some());
        assert!(rt.find("ctx-browser-favourite").is_none());
        assert!(rt.find("ctx-browser-reveal").is_none());
        rt.click("ctx-browser-preview");
        rt.frame(0.016);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while rt.state.browser.preview.is_busy() {
            assert!(std::time::Instant::now() < deadline, "preview timed out");
            rt.state.browser.preview.poll();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        rt.frame(0.016);
        let path = favourite_target(&rt.state)
            .expect("preview verified the project recording")
            .to_path_buf();
        right_click(&mut rt, "browser-row-0");
        assert!(rt.find("ctx-browser-location-pending").is_none());
        assert!(rt.find("ctx-browser-reveal").is_some());
        assert!(rt.find("ctx-browser-favourite").is_some());
        assert!(!rt.state.browser.core.is_favourite(&path));
        rt.click("ctx-browser-favourite");
        rt.frame(0.016);
        assert!(rt.state.browser.core.is_favourite(&path));
        assert!(rt.find("ctx-menu-popup").is_none());

        right_click(&mut rt, "browser-row-0");
        assert!(rt.find("ctx-menu-popup").is_some());
        rt.pointer_down(1200., 690.);
        rt.pointer_up(1200., 690.);
        rt.frame(0.016);
        assert!(
            rt.find("ctx-menu-popup").is_none(),
            "outside press light-dismisses the browser menu"
        );
        Ok(())
    }

    fn rect_of(rt: &Runtime<Studio>, key: &str) -> Option<[f32; 4]> {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    }

    fn select_first_row(rt: &mut Runtime<Studio>) {
        let (x, y) = rt.find("browser-row-0").expect("row visible");
        // At 560 the viewport shows only the top of the first row. Its
        // unclipped centre would click the status line instead.
        let (_, viewport_y) = rt.find("browser-rows-viewport").expect("rows viewport");
        let y = y.min(viewport_y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..12 {
            rt.frame(0.016);
        }
    }

    #[test]
    fn dock_preview_actions_stay_inside_the_zone_at_short_heights() -> anyhow::Result<()> {
        // WI-LAYOUT-06: with the default editor open, 720 leaves 113 points
        // for the preview. At 703 the full action stack just fits beside a
        // complete list row; one point shorter and the list takes priority.
        for height in [729., 720., 703., 702., 620., 560.] {
            let (mut rt, config) = isolated_at((1280., height))?;
            rt.state.layout.browser_open = true;
            rt.frame(0.);
            select_first_row(&mut rt);
            assert!(rt.state.browser.selected_path.is_some(), "row at {height}");

            let dock = rect_of(&rt, "browser-dock").expect("dock renders");
            let dock_bottom = dock[1] + dock[3];

            // The rows viewport — the dock's primary surface — never spills
            // into the editor, however short the window becomes.
            let viewport = rect_of(&rt, "browser-rows-viewport").expect("rows viewport");
            assert!(
                viewport[1] + viewport[3] <= dock_bottom + 0.5,
                "rows viewport stays inside the dock at {height}: {viewport:?} dock {dock:?}"
            );

            // Universal invariant: any preview control that renders anywhere
            // is fully inside the dock — never clipped, never spilled.
            let keys = [
                "browser-play",
                "browser-loop",
                "browser-clear",
                "browser-preview-normalize",
                "browser-preview-volume",
                "browser-target-arrange",
                "browser-target-track",
                "browser-target-sampler",
            ];
            for key in keys {
                if let Some(rect) = rect_of(&rt, key) {
                    assert!(
                        rect[1] >= dock[1] - 0.5 && rect[1] + rect[3] <= dock_bottom + 0.5,
                        "{key} never renders outside the dock at {height}: {rect:?} dock {dock:?}"
                    );
                }
            }

            if height >= 703. {
                // Sticky actions: whenever the zone mounts at realistic
                // heights every action is present and inside it — the
                // waveform, captions and titles yield before the actions do.
                let zone = rect_of(&rt, "browser-dock-preview")
                    .unwrap_or_else(|| panic!("preview zone mounts at {height}"));
                assert!(
                    zone[1] >= dock[1] && zone[1] + zone[3] <= dock_bottom + 0.5,
                    "the preview zone itself stays inside the dock: {zone:?} dock {dock:?}"
                );
                for key in keys {
                    let rect =
                        rect_of(&rt, key).unwrap_or_else(|| panic!("{key} renders at {height}"));
                    assert!(
                        rect[1] >= zone[1] - 0.5 && rect[1] + rect[3] <= zone[1] + zone[3] + 0.5,
                        "{key} stays inside the preview zone at {height}: rect {rect:?} zone {zone:?}"
                    );
                }
                assert!(viewport[3] >= 34. && viewport[1] + viewport[3] <= zone[1]);
                let volume = rect_of(&rt, "browser-preview-volume").unwrap();
                let play = rect_of(&rt, "browser-play").unwrap();
                let target = rect_of(&rt, "browser-target-arrange").unwrap();
                assert!(volume[3] >= 14. && volume[1] + volume[3] <= play[1]);
                assert!(play[1] + play[3] <= target[1]);
                let title = rect_of(&rt, "browser-dock-preview-title");
                assert_eq!(title.is_some(), height >= 729.);
                if let Some(title) = title {
                    assert!(title[1] >= zone[1] && title[1] + title[3] <= volume[1]);
                }
            } else {
                assert!(rect_of(&rt, "browser-dock-preview").is_none());
                assert!(keys.into_iter().all(|key| rect_of(&rt, key).is_none()));
            }
            drop(rt);
            std::fs::remove_dir_all(&config)?;
        }
        Ok(())
    }

    fn type_text(rt: &mut Runtime<Studio>, text: &str) {
        for ch in text.chars() {
            key(rt, rune::Key::Text(ch.to_string()));
        }
    }

    fn search_studio(page: crate::Page) -> anyhow::Result<Studio> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.browser.mode = Mode::Project;
        s.layout.browser_open = page == crate::Page::Arrange;
        s.layout.float_browser = false;
        s.switch(page);
        Ok(s)
    }

    fn search_runtime(page: crate::Page) -> anyhow::Result<Runtime<Studio>> {
        let size = (1280., 720.);
        let mut rt = rune::AppSpec {
            on_key: Some(crate::studio_key),
            ..rune::AppSpec::without_init("Studio", size, crate::view)
        }
        .with_state(search_studio(page)?)
        .on_key_capture(crate::studio_key_capture)
        .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);
        rt.settle_all();
        Ok(rt)
    }

    #[test]
    fn search_help_leads_from_text_to_commands_in_dock_and_page() -> anyhow::Result<()> {
        use rune::{Key, KeyEvent, Mods};
        let shortcut = if cfg!(target_os = "macos") {
            "Cmd+K"
        } else {
            "Ctrl+K"
        };
        let commands = KeyEvent {
            key: Key::Command('k'),
            mods: Mods {
                cmd: true,
                ctrl: !cfg!(target_os = "macos"),
                ..Default::default()
            },
        };
        for page in [crate::Page::Arrange, crate::Page::Browser] {
            let mut rt = search_runtime(page)?;
            let (x, y) = rt.find("browser-search").unwrap();
            rt.pointer_move(x, y);
            rt.frame(0.2);
            rt.frame(0.7);
            let (hint, _) = rt.help_tooltip().expect("search command guidance");
            assert!(
                hint.contains("Tab") && hint.contains(shortcut) && hint.contains("commands"),
                "{hint}"
            );
            let tree = rt.accessibility_tree();
            let (_, input) = tree
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some("browser-search"))
                .unwrap();
            assert_eq!(input.description(), Some(hint));
            rt.click("browser-search");
            type_text(&mut rt, "lead");
            rt.key(commands.clone());
            rt.key_up(commands.clone());
            rt.frame(0.016);
            assert!(!rt.state.commands.is_open());
            assert_eq!(rt.presented_focus_key(), Some("browser-search"));
            key(&mut rt, Key::Tab);
            rt.update(|_, tx| assert!(!tx.text_focused()));
            rt.key(commands.clone());
            rt.key_up(commands.clone());
            rt.frame(0.016);
            assert!(rt.state.commands.is_open());
            assert!(rt.state.page == page);
            assert_eq!(rt.state.browser.search.text, "lead");
        }
        Ok(())
    }

    #[test]
    fn search_escape_returns_to_arrange_but_only_blurs_in_browser_alone() -> anyhow::Result<()> {
        for page in [crate::Page::Arrange, crate::Page::Browser] {
            let mut rt = search_runtime(page)?;
            rt.click("browser-search");
            type_text(&mut rt, "lead");
            key(&mut rt, rune::Key::Escape);
            rt.frame(0.016);
            assert!(rt.state.page == crate::Page::Arrange);
            assert_eq!(rt.presented_focus_key(), Some("arrangement"));
            assert_eq!(
                rt.find("browser-search").is_some(),
                page == crate::Page::Arrange
            );
            assert_eq!(rt.state.browser.search.text, "lead");
        }
        // A detached Browser mounts the same content without Studio's
        // root Escape preview. Its field must not navigate the main page.
        let mut browser = Runtime::new(
            search_studio(crate::Page::Browser)?,
            |s: &Studio, _: &mut rune::Cx<Studio>| {
                let p = Palette::new(s.style, 1280., 720., 1.);
                super::view(s, &p, 1280., 720.)
            },
            (1280., 720.),
            Env::new(true, 1.),
        );
        browser.frame(0.);
        browser.click("browser-search");
        type_text(&mut browser, "lead");
        key(&mut browser, rune::Key::Escape);
        browser.update(|_, tx| assert!(!tx.text_focused()));
        assert!(browser.state.page == crate::Page::Browser);
        assert_eq!(browser.state.browser.search.text, "lead");
        Ok(())
    }

    #[test]
    fn empty_filtered_list_offers_reachable_clear_and_first_result_focus() -> anyhow::Result<()> {
        // WI-FIND-09: a filter combination that matches nothing used to leave
        // a silent empty list — no explanation, no way back except manually
        // re-editing every filter, and keyboard users stranded.
        let (mut rt, _config) = isolated_runtime()?;
        rt.state.layout.browser_open = true;
        rt.frame(0.);
        assert!(rt.find("browser-row-0").is_some(), "rows start populated");

        // Focus the search field and type a needle no project file matches.
        let (sx, sy) = rt.find("browser-search").expect("search field renders");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.016);
        type_text(&mut rt, "zzqxq");
        for _ in 0..4 {
            rt.frame(0.016);
        }
        assert!(
            rt.find("browser-row-0").is_none(),
            "the impossible needle empties the list"
        );
        let (cx, cy) = rt
            .find("browser-clear-filters")
            .expect("the empty filtered list offers a clear/reset control");

        // The control is keyboard-reachable: focus it directly and activate
        // with Enter, exactly as a keyboard user stranded in the list would.
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(0.016);
        assert!(
            rt.find("browser-row-0").is_some(),
            "clearing restores the unfiltered rows"
        );
        assert_eq!(
            rt.state.browser.search.text, "",
            "clearing empties the search text"
        );
        assert_eq!(
            focused_key(&rt).as_deref(),
            Some("browser-rows-viewport"),
            "focus lands on the rows so the first result is one Enter away"
        );
        assert_eq!(
            rt.state.browser.active_row, 0,
            "the first result is the active row after clearing"
        );
        Ok(())
    }

    #[test]
    fn audition_does_not_go_stale_when_the_selection_is_filtered_out() -> anyhow::Result<()> {
        // WI-FIND-09: an audition must never belong to a row the list no
        // longer shows — above all in the empty filtered list, where the
        // selection is invisible by construction. Null-audio consumes
        // wants-play every frame, so the honest headless oracle is the
        // membership verdict that drives the silencing: it is computed from
        // the rendered rows and paired with the exact selection it describes.
        let (mut rt, _config) = isolated_runtime()?;
        rt.poll = Some(crate::poll);
        rt.state.layout.browser_open = true;
        rt.frame(0.);
        select_first_row(&mut rt);
        let selected = rt
            .state
            .browser
            .selected_path
            .clone()
            .expect("selecting a row records the selection");
        let verdict = |rt: &Runtime<Studio>| rt.state.browser.selection_membership.borrow().clone();
        assert_eq!(
            verdict(&rt),
            (Some(selected.clone()), true),
            "a visible selection is verified visible"
        );

        let (sx, sy) = rt.find("browser-search").expect("search field renders");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.016);
        type_text(&mut rt, "zzqxq");
        for _ in 0..6 {
            rt.frame(0.016);
        }
        assert!(
            rt.find("browser-row-0").is_none(),
            "the needle excludes the auditioning row"
        );
        assert_eq!(
            verdict(&rt),
            (Some(selected.clone()), false),
            "the verdict reports the selection invisible, arming the silence"
        );
        assert!(
            !rt.state.browser.preview.is_playing(),
            "nothing plays for an invisible selection"
        );

        // Re-include the file: the silence was not a selection wipe — the
        // row is still the selection, simply not auditioning uninvited.
        rt.click("browser-clear-filters");
        for _ in 0..6 {
            rt.frame(0.016);
        }
        assert!(rt.find("browser-row-0").is_some(), "rows return");
        assert_eq!(
            verdict(&rt),
            (Some(selected), true),
            "the selection survives filtering and is visible again"
        );
        Ok(())
    }

    #[test]
    fn compact_browser_row_context_menu_opens_and_right_drag_does_not() -> anyhow::Result<()> {
        let (mut rt, _config) = isolated_runtime()?;
        rt.state.layout.browser_open = true;
        rt.frame(0.);
        assert!(
            rt.find("browser-row-0").is_some(),
            "compact project rows render"
        );
        right_click(&mut rt, "browser-row-0");
        assert!(
            rt.find("ctx-menu-popup").is_some(),
            "compact browser menu opens"
        );
        assert!(rt.find("ctx-browser-import-selected").is_some());

        let (x, y) = rt.find("browser-row-0").expect("row still exists");
        rt.pointer_down(1200., 690.);
        rt.pointer_up(1200., 690.);
        rt.frame(0.016);
        assert!(rt.find("ctx-menu-popup").is_none());
        rt.secondary_down(x, y);
        rt.pointer_move(x + 18., y + 2.);
        rt.secondary_up(x + 18., y + 2.);
        rt.frame(0.016);
        assert!(
            rt.find("ctx-menu-popup").is_none(),
            "right-drag past slop suppresses the compact row menu"
        );

        // The secondary-gesture drag hook must not displace the row's existing
        // primary-button in-app file drag payload.
        rt.pointer_down(x, y);
        rt.pointer_move(x + 22., y + 2.);
        assert!(
            rt.is_app_dragging(),
            "primary row drags still carry the browser file payload"
        );
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(!rt.is_app_dragging());
        Ok(())
    }

    #[test]
    fn breadcrumbs_keep_the_current_leaf_when_deep_paths_are_truncated() {
        let deep = if cfg!(windows) {
            PathBuf::from(r"C:\Users\person\AppData\Local\Temp\sample-library")
        } else {
            PathBuf::from("/home/person/music/sample-library")
        };
        let leaf = deep.clone();
        let (omitted, segments) = breadcrumb_segments(&deep);
        assert!(omitted);
        assert!(segments.len() <= 4);
        assert_eq!(segments.last(), Some(&leaf));

        let shallow = if cfg!(windows) {
            PathBuf::from(r"C:\Samples")
        } else {
            PathBuf::from("/samples")
        };
        let leaf = shallow.clone();
        let (omitted, segments) = breadcrumb_segments(&shallow);
        assert!(!omitted);
        assert_eq!(segments.last(), Some(&leaf));
    }
}
#[path = "browser_forge/sounds.rs"]
pub(crate) mod forge_sounds;
