//! Host-neutral factory/custom preset browsing state.
//!
//! The browser owns canonical query, cursor wraparound and preview-selection
//! semantics. Hosts own text-field focus, key routing, drawing, hit testing
//! and whether a preview is auditioned. All operations are UI/control-thread
//! patch-draft operations; this is not an audio parameter stream.

use super::control::LogicalRect;
use super::{Draft, FactoryModification, ForgeEditState, Preset, validate};
use serde::Serialize;
use serde_json::json;

/// Keyboard action applied to the currently filtered preset list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetBrowseKey {
    /// Move to the next match. With no cursor this previews the first match.
    Next,
    /// Move to the previous match. With no cursor this previews the last match.
    Previous,
    /// Preview the current match, defaulting to the first match.
    Submit,
    /// Reset the filter and restore the cursor to the active patch identity.
    /// Browser state only: the draft patch is never mutated, so the active
    /// patch is retained exactly across the reset.
    Reset,
}

/// Maximum canonical preset token length accepted by the v1 patch format.
pub const CUSTOM_PRESET_NAME_MAX_CHARS: usize = 64;

/// Why a candidate custom preset name cannot be used for a new library entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetNameConflict {
    /// The name collides with the immutable factory library, ignoring ASCII case.
    Factory,
    /// The name collides with an entry in the host-supplied library, ignoring
    /// ASCII case. The index is in that supplied library.
    Library { index: usize },
}

/// Trim and validate a custom preset name against the durable patch token
/// constraints. The canonical name keeps interior whitespace but removes outer
/// whitespace, is non-empty, contains no line breaks and is at most 64 chars.
pub fn custom_preset_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Forge preset name is empty".into());
    }
    if name.chars().count() > CUSTOM_PRESET_NAME_MAX_CHARS {
        return Err(format!(
            "Forge preset name must be at most {CUSTOM_PRESET_NAME_MAX_CHARS} characters"
        ));
    }
    if name.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
        return Err("Forge preset name cannot contain a line break".into());
    }
    Ok(name.to_owned())
}

/// Find a case-insensitive collision for an already validated candidate name.
/// Factory collisions win over host-library collisions because factory presets
/// are immutable and must never be shadowed.
pub fn custom_preset_name_conflict(name: &str, library: &[Preset]) -> Option<PresetNameConflict> {
    if rizz_dsp::forge::presets::ALL
        .iter()
        .any(|preset| preset.name.eq_ignore_ascii_case(name))
    {
        return Some(PresetNameConflict::Factory);
    }
    library
        .iter()
        .position(|preset| preset.name.eq_ignore_ascii_case(name))
        .map(|index| PresetNameConflict::Library { index })
}

/// Validate that a candidate can be added as a new entry in the supplied
/// library snapshot. Hosts own persistence and any explicit overwrite flow;
/// this canonical creation path never silently replaces an existing preset.
pub fn new_custom_preset_name(name: &str, library: &[Preset]) -> Result<String, String> {
    let name = custom_preset_name(name)?;
    match custom_preset_name_conflict(&name, library) {
        None => Ok(name),
        Some(PresetNameConflict::Factory) => {
            Err("Forge preset name conflicts with the factory library".into())
        }
        Some(PresetNameConflict::Library { .. }) => Err("Forge preset name already exists".into()),
    }
}

/// Capture the current canonical draft as a custom preset candidate. This is
/// pure UI/control-thread data construction: the host owns duplicate rechecks,
/// insertion, persistence, undo and whether the document draft is applied or
/// later rebound to the saved library entry. The patch stores the validated
/// preset token as metadata; playback still uses the actual override values.
pub fn custom_preset_from_draft(
    name: &str,
    draft: &Draft,
    mappings: &[super::Mapping],
    library: &[Preset],
) -> Result<Preset, String> {
    let name = new_custom_preset_name(name, library)?;
    let mut patch = draft.patch().clone();
    patch["preset"] = json!(name);
    validate(&patch)?;
    Ok(Preset {
        name,
        patch,
        mappings: mappings.to_vec(),
    })
}

/// Canonical immutable-factory metadata summary displayed with a factory row.
/// Custom presets return `None`; hosts must not invent substitute metadata.
pub fn factory_preset_metadata_summary(name: &str) -> Option<String> {
    let preset = rizz_dsp::forge::presets::find(name)?;
    Some(format!(
        "{} · {} · {}",
        preset.bank, preset.genre, preset.character
    ))
}

/// Canonical exact scoped metadata query. Values come from immutable factory
/// metadata, so quote the value rather than accepting loose full-text matches.
pub fn scoped_factory_metadata_query(field: &str, value: &str) -> String {
    format!("{field}:\"{value}\"")
}

/// Compact preset browser uses shorter rows. The width threshold is in
/// logical points before host display scaling.
pub const FACTORY_BROWSER_COMPACT_WIDTH: f32 = 420.;
/// Narrowest embedded browser surface supported by the shared contract.
pub const FACTORY_BROWSER_MINIMUM_WIDTH: f32 = 240.;
/// Smallest total browser height including search, one row and status.
pub const FACTORY_BROWSER_MINIMUM_HEIGHT: f32 = 96.;
pub const FACTORY_BROWSER_SEARCH_HEIGHT: f32 = 28.;
pub const FACTORY_BROWSER_STATUS_HEIGHT: f32 = 20.;
pub const FACTORY_BROWSER_GROUP_HEIGHT: f32 = 20.;
pub const FACTORY_BROWSER_COMPACT_ROW_HEIGHT: f32 = 26.;
pub const FACTORY_BROWSER_ROW_HEIGHT: f32 = 30.;
pub const FACTORY_BROWSER_SPACING: f32 = 4.;
pub const FACTORY_BROWSER_CLEAR_WIDTH: f32 = 56.;

/// Total browser chrome geometry in logical points before host scale. Row and
/// group rectangles in [`FactoryBrowserView`] use list-content coordinates:
/// hosts translate them by their scroll offset and clip them to `list_bounds`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct FactoryBrowserFrame {
    pub width: f32,
    pub height: f32,
    pub compact: bool,
    pub search_bounds: LogicalRect,
    pub clear_bounds: LogicalRect,
    pub list_bounds: LogicalRect,
    pub status_bounds: LogicalRect,
    pub row_height: f32,
}

/// Validate the deterministic compact/expanded browser chrome for a host
/// viewport. Width and height are logical points before host display scale.
pub fn factory_browser_frame(width: f32, height: f32) -> Result<FactoryBrowserFrame, String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("Forge preset browser geometry must be finite".into());
    }
    if width < FACTORY_BROWSER_MINIMUM_WIDTH {
        return Err(format!(
            "Forge preset browser width must be at least {FACTORY_BROWSER_MINIMUM_WIDTH} logical points"
        ));
    }
    if height < FACTORY_BROWSER_MINIMUM_HEIGHT {
        return Err(format!(
            "Forge preset browser height must be at least {FACTORY_BROWSER_MINIMUM_HEIGHT} logical points"
        ));
    }
    let compact = width < FACTORY_BROWSER_COMPACT_WIDTH;
    let row_height = if compact {
        FACTORY_BROWSER_COMPACT_ROW_HEIGHT
    } else {
        FACTORY_BROWSER_ROW_HEIGHT
    };
    let list_y = FACTORY_BROWSER_SEARCH_HEIGHT + FACTORY_BROWSER_SPACING;
    let list_height = height - list_y - FACTORY_BROWSER_STATUS_HEIGHT - FACTORY_BROWSER_SPACING;
    let search_width = width - FACTORY_BROWSER_CLEAR_WIDTH - FACTORY_BROWSER_SPACING;
    Ok(FactoryBrowserFrame {
        width,
        height,
        compact,
        search_bounds: LogicalRect::new(0., 0., search_width, FACTORY_BROWSER_SEARCH_HEIGHT),
        clear_bounds: LogicalRect::new(
            search_width + FACTORY_BROWSER_SPACING,
            0.,
            FACTORY_BROWSER_CLEAR_WIDTH,
            FACTORY_BROWSER_SEARCH_HEIGHT,
        ),
        list_bounds: LogicalRect::new(0., list_y, width, list_height),
        status_bounds: LogicalRect::new(
            0.,
            height - FACTORY_BROWSER_STATUS_HEIGHT,
            width,
            FACTORY_BROWSER_STATUS_HEIGHT,
        ),
        row_height,
    })
}

/// Visible clear/reset control for scoped search. Clearing keeps keyboard
/// navigation inside the browser and restores the cursor to the current
/// selected identity when that preset exists in the supplied library.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FactoryBrowserClearView {
    pub label: String,
    pub enabled: bool,
    pub restore_match_index: Option<usize>,
    pub bounds: LogicalRect,
    pub focus_order: usize,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// A non-focusable hierarchy header inserted when the filtered match order
/// enters a factory bank or the custom-preset group. Headers never consume
/// keyboard focus or match indices.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FactoryBrowserGroupView {
    pub title: String,
    pub bounds: LogicalRect,
    pub row_count: usize,
    pub accessibility_label: String,
}

/// Paint/hit/accessibility state for one filtered preset row. `match_index`
/// is the activation index within the current filtered list; pass it together
/// with `name` to `choose_match_named` so a stale row cannot activate a
/// different preset after the query or library changes. `focus_order`
/// starts after search (`0`) and clear (`1`), then follows filtered match order.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FactoryBrowserRowView {
    pub match_index: usize,
    pub library_index: usize,
    pub focus_order: usize,
    pub name: String,
    pub hierarchy: String,
    pub metadata_summary: Option<String>,
    pub selected: bool,
    pub cursor: bool,
    pub factory: bool,
    pub bounds: LogicalRect,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// One visual item in canonical paint/focus order. Group headers are not
/// focusable; row `focus_order` is the authoritative focus sequence.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum FactoryBrowserItem {
    Group(FactoryBrowserGroupView),
    Row(FactoryBrowserRowView),
}

/// Reusable host-neutral browser presentation contract. It contains no host
/// parameter IDs, pixels, platform handles, scroll position or focus objects.
/// Search has focus order zero and Clear focus order one; row focus order
/// follows filtered match order after them. Row activation is explicit
/// selection through `choose_match_named`; keyboard preview remains the
/// separate `preview_move`/`preview_key` semantic.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FactoryBrowserView {
    pub frame: FactoryBrowserFrame,
    pub query: String,
    pub search_label: String,
    pub search_help: String,
    pub clear: FactoryBrowserClearView,
    pub empty_text: String,
    pub status_text: String,
    pub status_accessibility: String,
    pub list_content_height: f32,
    pub groups: Vec<FactoryBrowserGroupView>,
    pub rows: Vec<FactoryBrowserRowView>,
    pub items: Vec<FactoryBrowserItem>,
}

fn browser_group_title(preset: &Preset) -> (String, bool) {
    if let Some(factory) = rizz_dsp::forge::presets::find(preset.name.as_str()) {
        (factory.bank.to_owned(), true)
    } else {
        ("Custom".to_owned(), false)
    }
}

/// Build deterministic factory/custom row hierarchy and geometry from the
/// current browser query, cursor and editor draft. This function is pure
/// presentation construction: it never mutates the draft or browser.
pub fn factory_browser_view(
    browser: &PresetBrowser,
    presets: &[Preset],
    draft: &Draft,
    frame: FactoryBrowserFrame,
) -> FactoryBrowserView {
    let matches = browser.matching_indices(presets);
    let status = browser.status(matches.len(), presets.len());
    let status_text = if let Some(position) = status.cursor_position {
        format!(
            "{position} of {} · {} total",
            status.match_count, status.total_count
        )
    } else {
        format!("{} / {}", status.match_count, status.total_count)
    };
    let status_accessibility = if let Some(position) = status.cursor_position {
        format!(
            "{position} of {} matching presets, {} presets total",
            status.match_count, status.total_count
        )
    } else {
        format!(
            "{} matching presets, {} presets total",
            status.match_count, status.total_count
        )
    };

    let mut groups = Vec::<FactoryBrowserGroupView>::new();
    let mut rows = Vec::with_capacity(matches.len());
    let mut y = 0.;
    let mut active_group: Option<(String, usize)> = None;
    for (match_index, library_index) in matches.iter().copied().enumerate() {
        let preset = &presets[library_index];
        let (group_title, factory) = browser_group_title(preset);
        if active_group.as_ref().map(|(title, _)| title) != Some(&group_title) {
            groups.push(FactoryBrowserGroupView {
                accessibility_label: format!("{group_title} presets"),
                title: group_title.clone(),
                bounds: LogicalRect::new(0., y, frame.width, FACTORY_BROWSER_GROUP_HEIGHT),
                row_count: 0,
            });
            active_group = Some((group_title.clone(), groups.len() - 1));
            y += FACTORY_BROWSER_GROUP_HEIGHT + FACTORY_BROWSER_SPACING;
        }
        if let Some((_, group_index)) = active_group {
            groups[group_index].row_count += 1;
        }

        let metadata_summary = factory
            .then(|| factory_preset_metadata_summary(&preset.name))
            .flatten();
        let selected = preset.name == draft.name();
        let cursor = browser.cursor() == Some(match_index);
        let mut help = format!("Replace the local draft with {}.", preset.name);
        if let Some(summary) = &metadata_summary {
            help.push_str(&format!(" Factory metadata: {summary}."));
        }
        if selected {
            help.push_str(" This is the current sound.");
        }
        if cursor {
            help.push_str(" Keyboard cursor.");
        }
        rows.push(FactoryBrowserRowView {
            match_index,
            library_index,
            focus_order: match_index + 2,
            name: preset.name.clone(),
            hierarchy: format!("{group_title} / {}", preset.name),
            metadata_summary,
            selected,
            cursor,
            factory,
            bounds: LogicalRect::new(0., y, frame.width, frame.row_height),
            accessibility_label: preset.name.clone(),
            accessibility_help: help,
        });
        y += frame.row_height + FACTORY_BROWSER_SPACING;
    }
    let list_content_height = if rows.is_empty() {
        0.
    } else {
        (y - FACTORY_BROWSER_SPACING).max(0.)
    };

    let mut items = groups
        .iter()
        .cloned()
        .map(FactoryBrowserItem::Group)
        .chain(rows.iter().cloned().map(FactoryBrowserItem::Row))
        .collect::<Vec<_>>();
    items.sort_by_key(|item| {
        let bounds = match item {
            FactoryBrowserItem::Group(group) => group.bounds,
            FactoryBrowserItem::Row(row) => row.bounds,
        };
        (bounds.y * 1000.) as i32
    });

    let restore_match_index = presets
        .iter()
        .position(|preset| preset.name == draft.name());
    let clear = FactoryBrowserClearView {
        label: "Clear".into(),
        enabled: !browser.query().is_empty(),
        restore_match_index,
        bounds: frame.clear_bounds,
        focus_order: 1,
        accessibility_label: "Clear preset search".into(),
        accessibility_help: if restore_match_index.is_some() {
            "Clear the search and restore the keyboard cursor to the current sound.".into()
        } else {
            "Clear the search. The current sound is not in the supplied preset library.".into()
        },
    };

    FactoryBrowserView {
        frame,
        query: browser.query().to_owned(),
        search_label: "Find preset".into(),
        search_help: concat!(
            "Filter presets by name or exact factory metadata. Plain text matches loosely; ",
            "use bank, genre, character or tag scopes such as bank:\"Bass\" for exact metadata."
        )
        .into(),
        clear,
        empty_text: "No presets match".into(),
        status_text,
        status_accessibility,
        list_content_height,
        groups,
        rows,
        items,
    }
}

/// Reusable session status combining immutable-factory modification state and
/// local unapplied-edit state. Hosts can show `compact_text` in constrained
/// chrome and expose `accessibility_text` as the full spoken status.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FactorySessionStatus {
    pub name: String,
    pub factory_modification: FactoryModification,
    pub edit_state: ForgeEditState,
    pub compact_text: String,
    pub accessibility_text: String,
}

pub fn factory_session_status(draft: &Draft) -> FactorySessionStatus {
    let factory_modification = draft.factory_modification();
    let edit_state = draft.edit_state();
    FactorySessionStatus {
        name: draft.name().to_owned(),
        factory_modification,
        edit_state,
        compact_text: format!(
            "{} · {} · {}",
            draft.name(),
            factory_modification.visual_caption(),
            edit_state.visual_caption()
        ),
        accessibility_text: format!(
            "{} · {} · {}",
            draft.name(),
            factory_modification.accessibility_caption(),
            edit_state.accessibility_caption()
        ),
    }
}

/// Count and cursor state suitable for visual and accessible status text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetBrowserStatus {
    pub match_count: usize,
    pub total_count: usize,
    /// One-based position within the filtered matches when a cursor exists.
    pub cursor_position: Option<usize>,
}

/// Canonical preset search/browser state shared by native hosts.
///
/// Typing a different query clears the keyboard cursor. Next/Previous wrap
/// through the filtered result list; with no cursor, Next starts at the first
/// match and Previous at the last. Submit uses the cursor or the first match.
/// Successful explicit selection clears the query so a reopened picker starts
/// from the full library. Failed selection preserves the query and cursor so
/// the musician does not lose their place.
#[derive(Clone, Debug, Default)]
pub struct PresetBrowser {
    query: String,
    cursor: Option<usize>,
}

impl PresetBrowser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Replace the query text. Any actual text edit resets keyboard browsing
    /// to the canonical no-cursor state.
    pub fn set_query(&mut self, query: impl Into<String>) {
        let query = query.into();
        if query != self.query {
            self.query = query;
            self.cursor = None;
        }
    }

    fn clear(&mut self) {
        self.query.clear();
        self.cursor = None;
    }

    /// Restore the keyboard cursor to the current selected preset identity
    /// when that identity is visible in the current filtered match list. This
    /// does not alter the query or draft. Returns the restored match index.
    pub fn restore_cursor_to_selection(
        &mut self,
        presets: &[Preset],
        selected_name: &str,
    ) -> Option<usize> {
        let matches = self.matching_indices(presets);
        self.cursor = matches
            .iter()
            .position(|index| presets[*index].name == selected_name);
        self.cursor
    }

    /// Clear the query and restore the keyboard cursor to the current
    /// selected preset identity when it exists in the supplied library. The
    /// draft is not mutated; clearing search is navigation, not selection.
    /// This is the supported host-facing clear operation.
    pub fn clear_query_to_selection(
        &mut self,
        presets: &[Preset],
        selected_name: &str,
    ) -> Option<usize> {
        self.query.clear();
        self.restore_cursor_to_selection(presets, selected_name)
    }

    /// Cursor within the filtered match list, not the unfiltered preset list.
    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    /// Indices into `presets` matching the current query, in library order.
    pub fn matching_indices(&self, presets: &[Preset]) -> Vec<usize> {
        let query = self.query.trim();
        presets
            .iter()
            .enumerate()
            .filter_map(|(index, preset)| preset.matches_query(query).then_some(index))
            .collect()
    }

    pub fn status(&self, match_count: usize, total_count: usize) -> PresetBrowserStatus {
        PresetBrowserStatus {
            match_count,
            total_count,
            cursor_position: (match_count != 0)
                .then(|| self.cursor.map(|index| index.min(match_count - 1) + 1))
                .flatten(),
        }
    }

    /// Move the cursor through a filtered list with wraparound. Returns the
    /// cursor within the match list. Empty lists and zero deltas leave or
    /// absence of a cursor otherwise unchanged.
    pub fn move_cursor(&mut self, match_count: usize, delta: isize) -> Option<usize> {
        if match_count == 0 {
            return None;
        }
        if delta == 0 {
            return self.cursor.map(|index| index.min(match_count - 1));
        }
        let len = match_count as isize;
        let next = match self.cursor {
            None if delta > 0 => 0,
            None => len - 1,
            Some(index) => (index as isize + delta).rem_euclid(len),
        };
        let next = next as usize;
        self.cursor = Some(next);
        Some(next)
    }

    /// The match-list index Submit would use: the cursor when present, or the
    /// first match by default.
    pub fn submission_index(&self, match_count: usize) -> Option<usize> {
        (match_count != 0).then(|| self.cursor.unwrap_or(0).min(match_count - 1))
    }

    /// Move through the filtered list and preview the landing preset.
    /// Positive/negative deltas preserve the canonical first/last opening
    /// behavior and wraparound. Empty result sets and zero deltas are no-ops.
    pub fn preview_move<'a>(
        &mut self,
        draft: &mut Draft,
        presets: &'a [Preset],
        delta: isize,
    ) -> Result<Option<&'a Preset>, String> {
        if delta == 0 {
            return Ok(None);
        }
        let matches = self.matching_indices(presets);
        let Some(index) = self.move_cursor(matches.len(), delta) else {
            return Ok(None);
        };
        let preset = &presets[matches[index]];
        draft.select(preset)?;
        Ok(Some(preset))
    }

    /// Apply one keyboard browsing action as a local draft preview selection.
    /// Returns the selected preset. Empty result sets are a no-op.
    pub fn preview_key<'a>(
        &mut self,
        draft: &mut Draft,
        presets: &'a [Preset],
        key: PresetBrowseKey,
    ) -> Result<Option<&'a Preset>, String> {
        match key {
            PresetBrowseKey::Next => self.preview_move(draft, presets, 1),
            PresetBrowseKey::Previous => self.preview_move(draft, presets, -1),
            PresetBrowseKey::Submit => {
                let matches = self.matching_indices(presets);
                let Some(index) = self.submission_index(matches.len()) else {
                    return Ok(None);
                };
                let preset = &presets[matches[index]];
                draft.select(preset)?;
                self.cursor = Some(index);
                Ok(Some(preset))
            }
            PresetBrowseKey::Reset => {
                self.clear_query_to_selection(presets, draft.name());
                Ok(None)
            }
        }
    }

    /// Explicitly choose a preset known to the host, such as a row activated
    /// outside the filtered browser. A successful selection clears the query
    /// and cursor; failure preserves them for correction or cancellation.
    /// Rows inside the filtered browser should normally use
    /// `choose_match_named` so stale row indices cannot select a hidden or
    /// different preset.
    pub fn choose<'a>(
        &mut self,
        draft: &mut Draft,
        preset: &'a Preset,
    ) -> Result<&'a Preset, String> {
        draft.select(preset)?;
        self.clear();
        Ok(preset)
    }

    /// Explicitly choose a row in the currently filtered match list. Both
    /// the row index and expected row identity are validated before any draft
    /// mutation, so a stale click after the query or library changed cannot
    /// select a different preset. Failure preserves query and cursor.
    pub fn choose_match_named<'a>(
        &mut self,
        draft: &mut Draft,
        presets: &'a [Preset],
        match_index: usize,
        expected_name: &str,
    ) -> Result<&'a Preset, String> {
        let matches = self.matching_indices(presets);
        let preset_index = *matches
            .get(match_index)
            .ok_or("Stale Forge preset browser row")?;
        let preset = &presets[preset_index];
        if preset.name != expected_name {
            return Err("Stale Forge preset browser row".into());
        }
        self.choose(draft, preset)
    }
}

/// Host-neutral factory preset tag presentation. Factory tags are immutable
/// metadata in canonical order; custom presets carry no factory metadata
/// and presentation must report their absence rather than inventing tags.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PresetTagView {
    pub name: String,
    /// Canonical factory tags in library order; empty for custom presets.
    pub tags: Vec<String>,
    /// True only for presets present in the canonical factory library.
    pub factory: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only factory preset tag presentation exact in canonical order.
pub fn preset_tag_view(name: &str, bounds: super::control::LogicalRect) -> PresetTagView {
    let factory = rizz_dsp::forge::presets::find(name);
    let tags: Vec<String> = factory
        .map(|factory| factory.tags.iter().map(|tag| (*tag).to_owned()).collect())
        .unwrap_or_default();
    let factory = factory.is_some();
    let text = if factory {
        format!("{name} · tags: {}", tags.join(", "))
    } else {
        format!("{name} · custom preset · no factory tags")
    };
    let accessibility_text = if factory {
        format!(
            "{name} is a factory preset with {} immutable tags in canonical order: {}.",
            tags.len(),
            tags.join(", ")
        )
    } else {
        format!("{name} is not a factory preset, so it carries no factory tags; none are invented.")
    };
    PresetTagView {
        name: name.to_owned(),
        tags,
        factory,
        text,
        accessibility_text,
        bounds,
    }
}

/// Host-neutral factory preset key-range presentation. Key ranges are
/// immutable factory metadata as inclusive MIDI note bounds; custom presets
/// carry no key range and presentation must report the absence rather than
/// inventing a full-range default.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PresetKeyRangeView {
    pub name: String,
    /// Inclusive MIDI bounds `[lo, hi]`; `None` for custom presets.
    pub range: Option<[u8; 2]>,
    /// Exact note names for the bounds when present.
    pub lo_name: Option<String>,
    pub hi_name: Option<String>,
    pub factory: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// MIDI note number to canonical note name (shared with the keybed).
fn midi_note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = note / 12;
    let octave_label = octave.saturating_sub(1);
    format!("{}{octave_label}", NAMES[usize::from(note % 12)])
}

/// Read-only key-range presentation exact in note names.
pub fn preset_key_range_view(
    name: &str,
    bounds: super::control::LogicalRect,
) -> PresetKeyRangeView {
    let factory = rizz_dsp::forge::presets::find(name);
    let range = factory.map(|factory| factory.key_range);
    let factory = factory.is_some();
    let lo_name = range.map(|[lo, _]| midi_note_name(lo));
    let hi_name = range.map(|[_, hi]| midi_note_name(hi));
    let text = match (range, &lo_name, &hi_name) {
        (Some([lo, hi]), Some(lo_name), Some(hi_name)) => {
            format!("{name} · key range {lo_name} ({lo}) – {hi_name} ({hi})")
        }
        _ => format!("{name} · custom preset · no factory key range"),
    };
    let accessibility_text = match (range, &lo_name, &hi_name) {
        (Some([lo, hi]), Some(lo_name), Some(hi_name)) => format!(
            "{name} plays across the inclusive factory key range {lo_name} to {hi_name}, MIDI notes {lo} through {hi}."
        ),
        _ => format!(
            "{name} is not a factory preset, so it carries no factory key range; none is invented."
        ),
    };
    PresetKeyRangeView {
        name: name.to_owned(),
        range,
        lo_name,
        hi_name,
        factory,
        text,
        accessibility_text,
        bounds,
    }
}

/// Host-neutral factory bank partition summary: exact per-bank preset
/// counts across the canonical library in stable order of first
/// appearance. Counts are exact integers, never approximated, and always
/// sum exactly to the library size.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BankPartitionView {
    /// `(bank, exact count)` pairs in canonical first-appearance order.
    pub banks: Vec<(String, usize)>,
    pub total: usize,
    pub text: String,
    pub accessibility_text: String,
}

/// Read-only bank partition summary exact across the canonical library.
pub fn bank_partition_view() -> BankPartitionView {
    let mut order: Vec<&'static str> = Vec::new();
    for factory in rizz_dsp::forge::presets::ALL {
        if !order.contains(&factory.bank) {
            order.push(factory.bank);
        }
    }
    let banks: Vec<(String, usize)> = order
        .iter()
        .map(|bank| {
            (
                (*bank).to_owned(),
                rizz_dsp::forge::presets::ALL
                    .iter()
                    .filter(|factory| factory.bank == *bank)
                    .count(),
            )
        })
        .collect();
    let total: usize = banks.iter().map(|(_, count)| count).sum();
    let summary = banks
        .iter()
        .map(|(bank, count)| format!("{bank} {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    let text = format!("factory banks · {summary} · total {total}");
    let accessibility_text = format!(
        "The factory library partitions exactly into {}: {total} presets in total.",
        banks
            .iter()
            .map(|(bank, count)| format!("{count} {bank} presets"))
            .collect::<Vec<_>>()
            .join(" and ")
    );
    BankPartitionView {
        banks,
        total,
        text,
        accessibility_text,
    }
}

/// Host-neutral preset display-color verification. Canonical factory
/// metadata carries name, bank, genre, character, tags and key range — no
/// display color exists. The factory `Color` type is a sound-variation
/// flavor internal to recipe expansion, not presentation metadata.
/// Presentation must not invent per-preset colors; bank identity is the
/// canonical grouping metadata.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PresetColorView {
    pub preset: String,
    /// Always true canonically: no display color metadata exists.
    pub color_absent: bool,
    /// Canonical grouping metadata that does exist.
    pub bank: Option<String>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only color-absence verification exact per canonical metadata.
pub fn preset_color_view(preset: &Preset, bounds: super::control::LogicalRect) -> PresetColorView {
    let bank = rizz_dsp::forge::presets::find(&preset.name).map(|factory| factory.bank.to_owned());
    let text = format!("{} · no display color metadata", preset.name);
    let accessibility_text = match &bank {
        Some(bank) => format!(
            "{} carries no display color metadata: canonical factory metadata is name, bank, genre, character, tags and key range only. Group by bank {bank} instead of inventing colors.",
            preset.name
        ),
        None => format!(
            "{} is a custom preset with no display color metadata. Do not fabricate per-preset colors.",
            preset.name
        ),
    };
    PresetColorView {
        preset: preset.name.to_owned(),
        color_absent: true,
        bank,
        text,
        accessibility_text,
        bounds,
    }
}

/// Host-neutral factory genre and character metadata presentation.
/// Canonical factory metadata carries genre and character strings for all
/// 128 factory presets; custom presets have neither and presentation must
/// disclose that rather than inventing classification.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PresetGenreView {
    pub preset: String,
    pub genre: Option<String>,
    pub character: Option<String>,
    /// True for custom presets: no canonical metadata exists.
    pub metadata_absent: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only genre/character presentation exact per canonical metadata.
pub fn preset_genre_view(preset: &Preset, bounds: super::control::LogicalRect) -> PresetGenreView {
    let factory = rizz_dsp::forge::presets::find(&preset.name);
    let genre = factory.map(|factory| factory.genre.to_owned());
    let character = factory.map(|factory| factory.character.to_owned());
    let metadata_absent = factory.is_none();
    let text = match (&genre, &character) {
        (Some(genre), Some(character)) => format!("{} · {genre} · {character}", preset.name),
        _ => format!("{} · no genre metadata", preset.name),
    };
    let accessibility_text = if metadata_absent {
        format!(
            "{} is a custom preset: no canonical genre or character metadata exists, and none should be invented.",
            preset.name
        )
    } else {
        format!(
            "{} is a {} preset with {} character, exactly as the canonical factory metadata states.",
            preset.name,
            genre.clone().unwrap_or_default(),
            character.clone().unwrap_or_default()
        )
    };
    PresetGenreView {
        preset: preset.name.clone(),
        genre,
        character,
        metadata_absent,
        text,
        accessibility_text,
        bounds,
    }
}
