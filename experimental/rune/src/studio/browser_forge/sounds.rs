//! Arrangement's Sounds panel, mounted as a child of `browser`.
//! These are bounded factory previews, not held notes on a track monitor.

use super::{Palette, PreviewStatus, Studio, clear_preview, stop_preview};
use crate::browser_forge::{banks, filtered, note_name};
use rizz_dsp::forge::presets::Preset;
use rizz_vm::forge::keybed::{KEYBED_MINIMUM_WIDTH, keybed_frame};
use rune::{El, Key, KeyEvent, TextEdit, TextStyle, Tx, el, text_input};

#[path = "sounds/controls.rs"]
mod controls;
#[cfg(test)]
#[path = "sounds/discovery_tests.rs"]
mod discovery_tests;
#[path = "sounds/split.rs"]
mod split;
#[path = "sounds/take.rs"]
mod take;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Collection {
    #[default]
    Library,
    Favourites,
    Recent,
}

// Keep filters local: the regular Browser may be docked alongside Sounds.
#[derive(Default)]
pub(super) struct State {
    search: TextEdit,
    bank: &'static str,
    collection: Collection,
    // The highlighted row survives stopping and borrowing the shared preview
    // for a file in the Browser. Never use a slot number as a preset identity.
    current: Option<&'static str>,
    favourites: std::collections::HashSet<&'static str>,
    recent: Vec<&'static str>,
    // Freeze the order for one visit so replaying a row can't move it under
    // the cursor or make arrow navigation bounce between the first two rows.
    recent_order: Vec<&'static str>,
    manual: bool,
    dense: bool,
    wheel: f32,
    generation: u64,
    review: std::cell::Cell<Option<controls::Replacement>>,
}

const FEATURED: [&str; 3] = ["Ballast", "Intake", "Live Wire"];
const RECENT_LIMIT: usize = 24;

impl State {
    fn results(&self) -> Vec<&'static Preset> {
        let mut rows = filtered(&self.search.text, self.bank, "", "", "");
        match self.collection {
            Collection::Recent => {
                return self
                    .recent_order
                    .iter()
                    .filter_map(|&name| rows.iter().copied().find(|row| row.name == name))
                    .collect();
            }
            Collection::Favourites => rows.retain(|row| self.favourites.contains(row.name)),
            Collection::Library => {}
        }
        // Preserve the original quick picks, then factory order, without
        // duplicating a result or bypassing either filter.
        rows.sort_by_key(|row| featured(row).unwrap_or(FEATURED.len()));
        rows
    }

    fn index(&self, rows: &[&Preset]) -> usize {
        rows.iter()
            .position(|row| Some(row.name) == self.current)
            .unwrap_or(0)
    }

    // The toolbar and keybed reuse control IDs across selections. Recheck
    // their captured target if the user changed rows before the next frame.
    fn is_current(&self, name: &str) -> bool {
        let rows = self.results();
        rows.get(self.index(&rows))
            .is_some_and(|row| row.name == name)
    }

    fn remember(&mut self, name: &'static str) {
        self.recent.retain(|&other| other != name);
        self.recent.insert(0, name);
        self.recent.truncate(RECENT_LIMIT);
    }
}

fn featured(row: &Preset) -> Option<usize> {
    FEATURED.iter().position(|&name| name == row.name)
}

fn row_key(row: &Preset) -> String {
    match featured(row) {
        Some(index) => format!("sounds-bass-{index}"),
        None => format!(
            "sounds-preset-{}",
            row.name.to_ascii_lowercase().replace([' ', '/'], "-")
        ),
    }
}

fn bank_label(bank: &'static str) -> &'static str {
    match bank {
        "" => "All",
        "Arp/Sequence" => "Arp",
        "FX/Riser/Impact" => "FX",
        "Pluck/Keys" => "Keys",
        _ => bank,
    }
}

fn refilter(s: &mut Studio) {
    stop(s);
    let sounds = &mut s.browser.sounds;
    sounds.wheel = 0.;
    let rows = sounds.results();
    sounds.current = rows.get(sounds.index(&rows)).map(|row| row.name);
}

fn choose_collection(s: &mut Studio, collection: Collection) {
    let sounds = &mut s.browser.sounds;
    sounds.collection = collection;
    if collection == Collection::Recent {
        sounds.recent_order.clone_from(&sounds.recent);
    }
    refilter(s);
}

fn toggle_favourite(s: &mut Studio, name: &'static str, tx: &mut Tx) {
    let sounds = &mut s.browser.sounds;
    if !sounds.favourites.contains(name) {
        sounds.favourites.insert(name);
        return;
    }
    let before = (sounds.collection == Collection::Favourites).then(|| sounds.results());
    sounds.favourites.remove(name);
    if let Some(mut rows) = before {
        let index = sounds.index(&rows);
        let removed_current = rows.get(index).is_some_and(|row| row.name == name);
        rows.retain(|row| row.name != name);
        // Keep the neighbour in the same slot, or the previous row at the end.
        let next = if removed_current {
            rows.get(index).or_else(|| rows.last())
        } else {
            rows.get(sounds.index(&rows))
        };
        sounds.current = next.map(|row| row.name);
        if removed_current {
            stop(s);
        }
        tx.focus_when_shown(
            next.map_or_else(|| "sounds-reset".into(), |row| row_key(row)),
            true,
        );
        tx.instant();
    }
}

fn choose_bank(s: &mut Studio, bank: &'static str) {
    s.browser.sounds.bank = bank;
    refilter(s);
}

// The lower banks have a complete C2 octave; the higher banks have C4.
fn base_note(row: &Preset) -> u8 {
    if row.key_range[1] < 72 { 36 } else { 60 }
}

fn audition(s: &mut Studio, row: &Preset) {
    play(s, row.name, base_note(row));
}

fn browse(s: &mut Studio, row: &Preset) {
    if s.browser.sounds.manual {
        stop(s);
        s.browser.sounds.current = Some(row.name);
    } else {
        audition(s, row);
    }
}

fn toggle_auto(s: &mut Studio) {
    s.browser.sounds.manual = !s.browser.sounds.manual;
    if s.browser.sounds.manual {
        stop(s);
    }
}

// A preview belongs to the highlighted preset. Held notes belong to the
// selected track, even if the musician is browsing a different category.
fn activity(s: &Studio) -> Option<String> {
    let track = s.song.doc().tracks().get(s.track)?;
    Some(format!("{}: {}", track.name(), held_notes(s)?))
}

fn held_notes(s: &Studio) -> Option<String> {
    let monitoring = crate::midiin::monitoring(s);
    let mut notes = Vec::new();
    let range = if monitoring { 0..=127 } else { 60..=72 };
    for pitch in range {
        let (down, sustained) = if monitoring {
            crate::midiin::key_state(s, pitch)
        } else {
            (false, false)
        };
        if down
            || crate::typing::held_pitch(s, pitch)
            || crate::typing::pointer_pitch(s) == Some(pitch)
        {
            notes.push(note_name(pitch));
        } else if sustained {
            notes.push(format!("{} (pedal)", note_name(pitch)));
        }
        if notes.len() == 8 {
            break;
        }
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

fn playable(s: &Studio) -> Option<&rizz_core::Track> {
    let track = s.song.doc().tracks().get(s.track)?;
    (rizzdaw_rune::controller::forge::live_midi(track)
        && track.native_instrument().is_some_and(|slot| slot.enabled)
        && !rizz_engine::freeze::is_frozen(track))
    .then_some(track)
}

fn perform(p: &Palette, track: &rizz_core::Track, width: f32) -> El {
    perform_button(p, track, width, "Play track · A–K")
}

fn perform_button(p: &Palette, track: &rizz_core::Track, width: f32, title: &str) -> El {
    let owner = track.id();
    let title = if width >= 120. { title } else { "A–K" };
    p.control("sounds-perform", title, width, false, |_| {})
        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            if playable(s).map(|t| t.id()) != Some(owner) || s.browser.sounds.review.get().is_some()
            {
                return;
            }
            stop(s);
            tx.focus("sounds-perform", true);
            s.notice = "Typing plays the selected track · move focus to release".into();
        })
        .label(format!(
            "Play {} with computer keys A through K",
            track.name()
        ))
        .help(format!(
            "Play {} · A W S E D F T G Y H U J K · C4–C5",
            track.name()
        ))
        .focus_fill(p.panel.mix(p.accent, 0.24))
        .press_on_return()
        .h(26. * p.scale)
}

fn monitor_button(s: &Studio, p: &Palette, width: f32, track: rizz_core::TrackId) -> El {
    let input = &s.midiin.input;
    let generation = input.generation();
    let session = s.session_id;
    let armed = s.midiin.monitor;
    let label = if width < 70. { "MIDI" } else { "Monitor" };
    let description = if armed {
        "Turn off MIDI monitoring and release notes"
    } else {
        "Monitor the connected MIDI input on the selected track"
    };
    p.control(
        "sounds-monitor",
        label,
        width,
        crate::midiin::monitoring(s),
        move |s| {
            // A delayed click must never opt a new device or a different track in.
            if s.session_id != session
                || s.midiin.monitor != armed
                || s.midiin.input.generation() != generation
                || !s.midiin.input.connected()
                || !crate::timeline_tools::sounds_visible(s)
                || s.song.doc().tracks().get(s.track).map(|t| t.id()) != Some(track)
            {
                return;
            }
            stop(s);
            crate::midiin::toggle_monitor(s);
        },
    )
    .label(description)
    .help(description)
    .press_on_return()
    .h(26. * p.scale)
}

#[derive(Clone, Copy)]
struct Grid {
    columns: usize,
    page: usize,
}

impl Grid {
    fn navigate(self, s: &mut Studio, item: &Preset, event: &KeyEvent, tx: &mut Tx) -> bool {
        if !event.mods.is_empty() || s.performance_take.active() {
            return false;
        }
        let rows = s.browser.sounds.results();
        let Some(index) = rows.iter().position(|row| row.name == item.name) else {
            return false;
        };
        let next = match &event.key {
            Key::Enter => {
                if !tx.key_repeat() {
                    audition(s, item);
                }
                return true;
            }
            Key::Text(k) if k.eq_ignore_ascii_case("f") => {
                if !tx.key_repeat() {
                    toggle_favourite(s, item.name, tx);
                }
                return true;
            }
            Key::Text(k) if k == "/" => {
                tx.focus("sounds-search", true);
                return true;
            }
            Key::Text(k) if k.eq_ignore_ascii_case("v") => {
                tx.focus("sounds-volume", true);
                return true;
            }
            Key::Text(k) if k.eq_ignore_ascii_case("p") => {
                // Tab can focus an unselected result. Point the piano at
                // that preset without sounding it until an explicit Enter.
                if !tx.key_repeat() {
                    if index != s.browser.sounds.index(&rows) {
                        stop(s);
                        s.browser.sounds.current = Some(item.name);
                    }
                    tx.focus_when_shown(format!("sounds-key-{}", base_note(item)), true);
                    tx.instant();
                }
                return true;
            }
            Key::Text(k) if k.eq_ignore_ascii_case("m") => {
                if !tx.key_repeat() {
                    toggle_auto(s);
                }
                return true;
            }
            Key::Left => index.saturating_sub(1),
            Key::Right => index + 1,
            Key::Up => index.saturating_sub(self.columns),
            Key::Down => index + self.columns,
            Key::PageUp => index.saturating_sub(self.page),
            Key::PageDown => index + self.page,
            Key::Home => 0,
            Key::End => usize::MAX,
            _ => return false,
        };
        let next = next.min(rows.len().saturating_sub(1));
        if next != index
            && let Some(row) = rows.get(next)
        {
            browse(s, row);
            tx.focus_when_shown(row_key(row), true);
            tx.instant();
        }
        true
    }
}

fn focus_selection(s: &Studio, tx: &mut Tx) {
    let sounds = &s.browser.sounds;
    let rows = sounds.results();
    let target = rows.get(sounds.index(&rows));
    tx.focus_when_shown(
        target.map_or_else(|| "sounds-reset".into(), |row| row_key(row)),
        true,
    );
    tx.instant();
}

fn stop_and_return(s: &mut Studio, tx: &mut Tx) {
    stop(s);
    focus_selection(s, tx);
}

fn browser_key(s: &mut Studio, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !event.mods.is_empty() || s.performance_take.active() {
        return false;
    }
    let Some(focus) = tx.focused() else {
        return false;
    };
    if focus != "sounds-search" {
        // Keep text entry and the track's typing keyboard out of audition.
        if matches!(&event.key, Key::Text(k) if k.eq_ignore_ascii_case("x"))
            && (focus.starts_with("sounds-bass-")
                || focus.starts_with("sounds-preset-")
                || focus.starts_with("sounds-key-")
                || matches!(
                    focus,
                    "sounds-preview"
                        | "sounds-stop"
                        | "sounds-volume"
                        | "sounds-auto"
                        | "sounds-favourite"
                ))
        {
            if !tx.key_repeat() {
                stop_and_return(s, tx);
            }
            return true;
        }
        if event.key == Key::Down
            && (focus.starts_with("sounds-bank")
                || focus.starts_with("sounds-tag-")
                || matches!(
                    focus,
                    "sounds-favourites" | "sounds-recent" | "sounds-collection"
                ))
        {
            focus_selection(s, tx);
            return true;
        }
        return false;
    }
    if !matches!(event.key, Key::Down | Key::Enter) {
        return false;
    }
    if tx.key_repeat() && event.key == Key::Enter {
        return true;
    }
    if let Some(row) = s.browser.sounds.results().first() {
        if event.key == Key::Enter {
            audition(s, row);
        } else {
            browse(s, row);
        }
        tx.focus_when_shown(row_key(row), true);
        tx.instant();
    }
    true
}

fn edit_block(s: &Studio) -> Option<&'static str> {
    let ctl = &s.song.ctl;
    if s.prompt.is_some()
        || s.project_path.active()
        || crate::mix::busy(s)
        || s.record.active()
        || s.performance_take.active()
        || s.midiin.active()
        || s.automation.active()
        || crate::forge::pending(s)
        || crate::forge::editing(s)
        || s.forge.replace.is_some()
        || ctl.undo_stack().in_gesture()
        || ctl.plugin_changes_pending()
        || ctl.browser_import_active()
    {
        return Some("Finish the current take, edit or import first");
    }
    #[cfg(all(feature = "manifold-experimental", feature = "workspace-experimental"))]
    if crate::native_part::discovery::busy(s) || crate::grain_panel::print_pending(s) {
        return Some("Finish the instrument draft or print first");
    }
    #[cfg(all(
        feature = "manifold-experimental",
        not(feature = "workspace-experimental")
    ))]
    if crate::native_part::draft_pending(s) || crate::native_part::print_pending(s) {
        return Some("Finish the instrument draft or print first");
    }
    if ctl.extensions().newer_schema.is_some() {
        return Some("Newer project is read-only");
    }
    if s.lost {
        return Some("Restore audio before editing instruments");
    }
    None
}

fn add(s: &mut Studio, name: &'static str, tx: &mut rune::Tx) {
    if !s.browser.sounds.is_current(name) || !crate::timeline_tools::sounds_visible(s) {
        return;
    }
    if let Some(reason) = edit_block(s) {
        s.notice = reason.into();
        return;
    }
    stop(s);
    let mut added = None;
    s.run(|ctl| {
        added = Some(ctl.add_live_forge_track(name)?);
        Ok(())
    });
    if let Some(index) =
        added.and_then(|id| s.song.doc().tracks().iter().position(|t| t.id() == id))
    {
        s.browser.sounds.remember(name);
        s.select_track(index);
        s.reveal_track();
        tx.focus_when_shown("sounds-perform", true);
        s.notice = format!("Added {name} · play A W S E D F T G Y H U J K");
    }
}

fn play(s: &mut Studio, preset: &'static str, pitch: u8) {
    if s.performance_take.active() || s.browser.sounds.review.get().is_some() {
        return;
    }
    // Clear the previous row's ownership and seek position. This also lets
    // an identical key retrigger from the cache after Stop or output loss.
    clear_preview(s);
    s.browser.sounds.generation = s.browser.sounds.generation.wrapping_add(1);
    s.browser.sounds.current = Some(preset);
    s.browser.sounds.remember(preset);
    s.browser.selected_forge = Some(preset);
    let allowed = crate::preview_allowed(s);
    s.browser
        .preview
        .select_forge_preset(preset, s.song.doc().tempo().get(), pitch, allowed);
    // Even a silent render initially requests playback. Only Studio's
    // normal commit_preview after transport telemetry can authorize a start.
    if !allowed {
        stop_preview(s);
    }
}

/// Close only this surface's audition. A regular Browser selection owns a row.
pub(crate) fn stop(s: &mut Studio) {
    // Also called when the dock closes or a take takes over the surface.
    s.browser.sounds.review.set(None);
    s.browser.sounds.generation = s.browser.sounds.generation.wrapping_add(1);
    if s.browser.selected_path.is_none() && s.browser.selected_forge.is_some() {
        clear_preview(s);
    }
}

fn status(s: &Studio, row: &Preset, active: bool, pitch: Option<u8>) -> String {
    let preview = &s.browser.preview;
    let preset = row.name;
    if s.browser.selected_path.is_some() || s.browser.selected_forge != Some(preset) {
        return format!("Preview preset: {preset}");
    }
    let note = pitch.map(note_name).unwrap_or_default();
    match preview.status() {
        PreviewStatus::Failed(error) => error.clone(),
        PreviewStatus::Loading(_) if !crate::preview_allowed(s) => {
            format!("Output off · Rendering {preset} · {note}")
        }
        PreviewStatus::Loading(_) => format!("Rendering {preset} · {note}"),
        _ => {
            let state = if let Some(error) = preview.playback_error() {
                error
            } else if !crate::preview_allowed(s) {
                "Output off"
            } else if preview.is_playing() {
                if preview.volume() == 0. {
                    "Preview muted"
                } else if preview.looping() {
                    "Looping"
                } else {
                    "Previewing"
                }
            } else if active {
                "Starting…"
            } else {
                "Ready"
            };
            format!("{state} · {preset} · {note}")
        }
    }
}

fn search_bar(s: &Studio, p: &Palette, width: f32) -> El {
    let u = p.scale;
    // Even with Monitor on the top row the 240-point panel has 74 points here.
    let (caption, button) = if width >= 210. {
        ("User presets…", 108.)
    } else if width >= 120. {
        ("Saved…", 60.)
    } else {
        ("User", 38.)
    };
    let clear = width >= 196. && !s.browser.sounds.search.text.is_empty();
    let field = width - button - 4. - if clear { 32. } else { 0. };
    let search = text_input(&s.browser.sounds.search, TextStyle::new(12. * u, 500.))
        .key("sounds-search")
        .label("Search Forge factory sounds")
        .help("Combine names and tags, e.g. bass reese or genre:garage · ↓ browse · Enter preview")
        .single_line()
        .placeholder(
            if field >= 210. {
                "Search presets or tags · e.g. reese"
            } else if field < 54. {
                "…"
            } else if field < 110. {
                "Search"
            } else {
                "Search sounds"
            },
            p.dim,
        )
        .size(field * u, 26. * u)
        .padding(5. * u)
        .color(p.ink)
        .fill(p.bg)
        .radius(4. * u)
        .focus_ring(1., 1., p.accent)
        .on_edit(|s: &mut Studio| &mut s.browser.sounds.search)
        .on_input_change(|s: &mut Studio, _| refilter(s));
    let session = s.session_id;
    let saved = p.control("sounds-user-bank", caption, button, false, |_| {})
        .label("Open saved Forge user presets")
        .help("Import, filter or compare saved presets. Apply changes the selected MIDI or Forge track.")
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if s.session_id == session && !tx.key_repeat() && crate::timeline_tools::sounds_visible(s) {
                super::user_presets::open_from_sounds(s, tx);
            }
        })
        .press_on_return()
        .h(26. * u);
    let mut bar = el()
        .size(width * u, 26. * u)
        .child(search.absolute(0., 0.))
        .child(saved.absolute((width - button) * u, 0.));
    if clear {
        bar = bar.child(
            p.control("sounds-clear", "×", 28., false, |_| {})
                .label("Clear preset search and tag filters")
                .help("Clear search and tags · keep category and collection")
                .on_press(|s: &mut Studio, tx: &mut Tx| {
                    s.browser.sounds.search = TextEdit::default();
                    refilter(s);
                    tx.focus("sounds-search", true);
                })
                .press_on_return()
                .h(26. * u)
                .absolute((field + 4.) * u, 0.),
        );
    }
    bar
}

fn add_button(s: &Studio, p: &Palette, preset: &'static str, width: f32) -> El {
    let session = s.session_id;
    let generation = s.browser.sounds.generation;
    let revision = s.song.ctl.document_revision();
    let title = if width >= 130. {
        "Add as new track"
    } else if width >= 100. {
        "Add new track"
    } else {
        "Add"
    };
    let reason = edit_block(s);
    let help = reason.map_or_else(
        || format!("Create a new track with {preset} and focus its computer keys. Existing tracks stay unchanged."),
        str::to_owned,
    );
    p.text_button("sounds-add", title, width, true, reason.is_none(), |_| {})
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if reason.is_none()
                && !tx.key_repeat()
                && s.session_id == session
                && s.browser.sounds.generation == generation
                && s.song.ctl.document_revision() == revision
                && s.browser.sounds.review.get().is_none()
            {
                add(s, preset, tx);
            }
        })
        .label(format!("Add {preset} as a new playable Forge track"))
        .help(help)
        .press_on_return()
        .h(26. * p.scale)
}

fn pager(p: &Palette, rows: &[&'static Preset], first: usize, page: usize) -> El {
    let u = p.scale;
    let mut pair = el().size(56. * u, 26. * u);
    for (key, label, help, offset, start) in [
        (
            "sounds-prev",
            "‹",
            "Previous page",
            0.,
            first.saturating_sub(page),
        ),
        ("sounds-next", "›", "Next page", 30., first + page),
    ] {
        let target = rows.get(start).copied().filter(|_| start != first);
        pair = pair.child(
            p.control(key, label, 26., false, |_| {})
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if let Some(row) = target {
                        browse(s, row);
                        tx.focus_when_shown(row_key(row), true);
                        tx.instant();
                    }
                })
                .label(help)
                .help(help)
                .disabled(target.is_none())
                .press_on_return()
                .h(26. * u)
                .absolute(offset * u, 0.),
        );
    }
    pair
}

fn reset(sounds: &State, p: &Palette, width: f32) -> El {
    let message = match sounds.collection {
        Collection::Favourites if sounds.favourites.is_empty() => "No favourites · Show all sounds",
        Collection::Recent if sounds.recent.is_empty() => "No recents · Show all sounds",
        _ => "No matches · Clear filters",
    };
    p.control("sounds-reset", message, width, false, |_| {})
        .on_press(|s: &mut Studio, tx: &mut Tx| {
            s.browser.sounds.search = TextEdit::default();
            s.browser.sounds.bank = "";
            choose_collection(s, Collection::Library);
            tx.focus("sounds-search", true);
        })
        .press_on_return()
}

/// Width and height are host points. Reserve at least 240 × 144 at scale 1.
pub(crate) fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    if let Some(progress) = s.performance_take.progress() {
        return take::view(s, p, w, h, progress);
    }
    let u = p.scale;
    let width = w / u;
    let inner = width - 16.;
    let wide = width >= 800.;
    let sounds = &s.browser.sounds;
    let rows = sounds.results();
    let current = sounds.index(&rows);
    let selected = s.browser.selected_forge.filter(|&name| {
        s.browser.selected_path.is_none() && rows.get(current).is_some_and(|r| r.name == name)
    });
    let preview = &s.browser.preview;
    let active = selected.is_some() && (preview.is_playing() || preview.playback_pending());
    // The preview cache key ends in the requested MIDI pitch. Read it for
    // display only; the keyboard always sends the VM frame's own pitch.
    let pitch = selected.and_then(|_| {
        preview
            .selected_path()?
            .file_name()?
            .to_str()?
            .parse::<u8>()
            .ok()
    });
    let mut panel = el()
        .key("sounds")
        .role("group")
        .label("Sounds · Forge factory and saved presets")
        .size(w, h)
        .fill(p.panel);
    if let Some(review) = sounds.review.get() {
        if review.valid(s) {
            return panel.child(review.view(s, p, width, h / u));
        }
        // Once invalidated, switching back to the same lane cannot revive it.
        sounds.review.set(None);
    }
    panel = panel.on_key_preview(browser_key);
    let can_split = wide && h >= 240. * u;
    if can_split && !sounds.dense {
        return panel.child(split::view(
            s,
            p,
            [width, h / u],
            &rows,
            current,
            active,
            pitch,
        ));
    }
    // Four 72-point cells fit from 316 points. Below that, keep the
    // three-column grid and leave the whole toolbar slot to Search.
    let show_density = width >= 316.;
    let dense = show_density && sounds.dense;
    let (cell_width, min_columns, row_step, row_height, reserved) = if dense {
        // 65 above results, 24 for the preview keys, 28 for the footer.
        (108., 4., 26., 24., 117.)
    } else {
        (140., 3., 30., 26., 150.)
    };
    let columns = ((inner + 4.) / cell_width).floor().max(min_columns) as usize;
    let lines = ((h / u - reserved) / row_step).floor().max(1.) as usize;
    let grid = Grid {
        columns,
        page: columns * lines,
    };
    let first = current / grid.page * grid.page;
    let count = rows.len();
    let search_x = if show_density { 80. } else { 8. };
    // Leave room for Search even when paging, Monitor and Play share its row.
    let tight = wide && width < 856.;
    let add_width = if width >= 500. && !tight {
        134.
    } else if width >= 400. {
        106.
    } else {
        44.
    };
    let add_x = width - 64. - add_width;
    let replace_space = if width >= 420. { 88. } else { 0. };
    let actions_x = add_x - replace_space;
    let connected = s.midiin.input.connected();
    let monitor_space = if connected { 88. } else { 0. };
    let monitor_above = connected && width < 300.;
    let search_end = if wide {
        actions_x - if tight { 300. } else { 322. } - monitor_space
    } else if monitor_above {
        add_x - 50.
    } else {
        actions_x - 6.
    };
    if show_density {
        panel = panel.child(split::density(sounds, p).absolute(8. * u, 5. * u));
    }
    panel = panel.child(search_bar(s, p, search_end - search_x).absolute(search_x * u, 5. * u));
    let (pager_x, pager_y) = if wide {
        (search_end + 6., 5.)
    } else {
        let (filters, filters_width) = controls::filters(sounds, p, width);
        panel = panel.child(filters);
        (filters_width + 12., 35.)
    };
    panel = panel.child(pager(p, &rows, first, grid.page).absolute(pager_x * u, pager_y * u));
    let position = if wide {
        format!("{} / {count} sounds", (current + 1).min(count))
    } else {
        format!(
            "{}/{}",
            first / grid.page + usize::from(count > 0),
            count.div_ceil(grid.page)
        )
    };
    let perform_width = if tight {
        120.
    } else if width >= 400. + monitor_space {
        142.
    } else {
        40.
    };
    if wide || pager_x + 110. <= width - 8. - perform_width - monitor_space {
        panel = panel.child(
            p.label(position, 11., 550., p.dim)
                .absolute((pager_x + 60.) * u, (pager_y + 6.) * u),
        );
    }
    if let Some(track) = playable(s) {
        let size = perform_width;
        let x = if wide {
            actions_x - size - 6.
        } else {
            width - size - 8.
        };
        if connected {
            let monitor_width = if width >= 350. { 82. } else { 38. };
            let (mx, my) = if monitor_above {
                (add_x - 44., 5.)
            } else {
                (x - monitor_width - 6., pager_y)
            };
            panel = panel
                .child(monitor_button(s, p, monitor_width, track.id()).absolute(mx * u, my * u));
        }
        let mut keys = perform_button(p, track, size, &format!("A–K · {}", track.name()));
        if s.performance_take.recording() {
            // At minimum size the footer has no room for a status line.
            let target = split::destination(s, activity(s));
            keys = keys
                .label(format!("{target} · Play with computer keys A through K"))
                .help(target)
                .fill(p.panel.mix(p.tokens.danger, 0.16))
                .focus_fill(p.panel.mix(p.tokens.danger, 0.16))
                .border(2. * u, p.tokens.danger);
        }
        panel = panel.child(keys.absolute(x * u, pager_y * u));
    }
    if let Some(row) = rows.get(current) {
        panel = panel.child(add_button(s, p, row.name, add_width).absolute(add_x * u, 5. * u));
        if replace_space > 0. {
            panel = panel
                .child(controls::replace_button(s, p, row.name).absolute(actions_x * u, 5. * u));
        }
    }
    panel = panel.child(controls::stop_button(p, active).absolute(w - 58. * u, 5. * u));
    if wide {
        panel = panel.child(controls::filters(sounds, p, width).0);
    }
    let Some(&row) = rows.get(current) else {
        return panel.child(reset(sounds, p, inner).absolute(8. * u, 66. * u));
    };
    let step = (inner + 4.) / columns as f32;
    for (slot, &item) in rows.iter().skip(first).take(grid.page).enumerate() {
        panel = panel.child(
            result(
                sounds,
                p,
                grid,
                item,
                current == first + slot,
                [step - 4., row_height],
            )
            .absolute(
                (8. + (slot % columns) as f32 * step) * u,
                (65. + (slot / columns) as f32 * row_step) * u,
            ),
        );
    }
    let held = activity(s);
    let preview_status = status(s, row, active, pitch);
    let status = if held.is_some() || s.record.active() || s.midiin.active() {
        format!("{} · {preview_status}", split::destination(s, held))
    } else if playable(s).is_some() {
        format!("{preview_status} · {}", split::destination(s, None))
    } else {
        format!("{preview_status} · Enter preview · X stop · P piano · F favourite")
    };
    let footer =
        controls::footer(s, p, inner, row, Some(status), active).absolute(8. * u, h - 25. * u);
    let key_y = (65. + row_step * lines as f32) * u;
    let key_height = h - key_y - 28. * u;
    panel
        .child(
            keyboard(
                p,
                row,
                inner * u,
                key_height,
                pitch.filter(|_| preview.is_playing() && crate::preview_allowed(s)),
            )
            .absolute(8. * u, key_y),
        )
        .child(footer)
}

fn result(
    sounds: &State,
    p: &Palette,
    grid: Grid,
    item: &'static Preset,
    chosen: bool,
    [width, height]: [f32; 2],
) -> El {
    let u = p.scale;
    let favourite = sounds.favourites.contains(item.name);
    let title = if favourite {
        format!("★ {}", item.name)
    } else {
        item.name.to_owned()
    };
    let action = if sounds.manual { "Select" } else { "Preview" };
    let mark = if favourite { " · favourite" } else { "" };
    let details = format!(
        "{} · {} · {} · {}",
        item.name, item.bank, item.genre, item.character
    );
    let list = grid.columns == 1;
    let name_width = if list {
        (width * 0.38).max(120.)
    } else {
        width - 12.
    };
    let x = if list { 12. } else { 6. };
    let y = (height - 16.) * 0.5;
    let fill = if chosen {
        p.panel.mix(p.accent, 0.18)
    } else if list {
        p.bg
    } else {
        p.tokens.raised
    };
    let title = p
        .label(
            title,
            if list { 13. } else { 12. },
            600.,
            if chosen { p.accent } else { p.ink },
        )
        .max_lines(1)
        .truncate()
        .size(name_width * u, 16. * u)
        .absolute(x * u, y * u);
    let mut cell = el().key(row_key(item))
        .role("button")
        .a11y_selected(chosen)
        .label(format!("{action} {details}{mark}"))
        .help(format!(
            "{details} · Arrows browse · PgUp/PgDn page · Enter preview · P piano · X stop and return · F favourite · / search · M auto/manual · V volume"
        ))
        .focusable(true)
        .focus_ring(2., -1., p.accent)
        .size(width * u, height * u)
        .radius(4. * u)
        .fill(fill)
        .hover_fill(p.grid.mix(p.accent, 0.16))
        .on_press(move |s: &mut Studio, _: &mut Tx| browse(s, item))
        .press_on_return()
        .on_key_preview(move |s: &mut Studio, event, tx| grid.navigate(s, item, event, tx))
        .child(title);
    if chosen {
        cell = cell.child(
            el().size(3. * u, (height - 8.) * u)
                .radius(2. * u)
                .fill(p.accent)
                .absolute(0., 4. * u),
        );
    }
    if list {
        let count = if width >= 412. { 3 } else { 2 };
        let step = (width - x - name_width - 8.) / count as f32;
        for (i, text) in [bank_label(item.bank), item.character, item.genre]
            .into_iter()
            .take(count)
            .enumerate()
        {
            cell = cell.child(
                p.label(text, 12., 500., if chosen { p.ink } else { p.dim })
                    .max_lines(1)
                    .truncate()
                    .size((step - 4.) * u, 16. * u)
                    .absolute((x + name_width + 4. + step * i as f32) * u, y * u),
            );
        }
    }
    cell
}

fn keyboard(p: &Palette, row: &Preset, width: f32, key_height: f32, playing: Option<u8>) -> El {
    let u = p.scale;
    let preset = row.name;
    let mut panel = el()
        .size(width, key_height.max(0.))
        .role("group")
        .label(format!("Preview keyboard · {preset}"));
    if key_height < 20. * u {
        return panel;
    }
    // Use the shared one-octave geometry even in a wide panel. Render black
    // keys last so they own the overlapping hit targets just as in Forge.
    let base = base_note(row);
    let octave = (base / 12) as i8 - 1;
    let Ok(frame) = keybed_frame(KEYBED_MINIMUM_WIDTH, 300., octave) else {
        return panel;
    };
    let sx = width / frame.keyboard_bounds.width;
    let sy = key_height / frame.keyboard_bounds.height;
    for key in frame.white_keys.iter().chain(&frame.black_keys) {
        let note = key.key;
        let name = note_name(note);
        let b = key.bounds;
        let height = b.height * sy;
        let cell = crate::forge::keybed::face::Face {
            black: key.black,
            held: playing == Some(note),
            sustained: false,
            note: &name,
            typing: None,
        }
            .paint(p, &format!("sounds-key-{note}"), (b.width * sx - u).max(u), height)
            .role("button")
            .label(format!("Preview {preset} {name}"))
            .help(format!("{preset} · {name} · ← → choose a note · Enter preview · X stop and return to the preset"))
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .absolute(b.x * sx, 0.)
            .press_on_return()
            .on_key_preview(move |s: &mut Studio, event, tx| {
                if !event.mods.is_empty() {
                    return false;
                }
                let target = match event.key {
                    Key::Left => (note - 1).max(base),
                    Key::Right => (note + 1).min(base + 12),
                    Key::Home => base,
                    Key::End => base + 12,
                    _ => return false,
                };
                if s.browser.sounds.is_current(preset) {
                    tx.focus(format!("sounds-key-{target}"), true);
                }
                true
            })
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                if !tx.key_repeat() && s.browser.sounds.is_current(preset) {
                    play(s, preset, note);
                }
            });
        panel = panel.child(cell);
    }
    panel
}

#[cfg(test)]
#[path = "sounds_layout.rs"]
mod sounds_layout;

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};
    use std::time::{Duration, Instant};

    fn key(rt: &mut Runtime<Studio>, key: Key) {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    #[test]
    fn split_list_keeps_preview_and_recording_destinations_separate() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Destinations.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.browser = crate::browser::State::new(dir.path());
        s.page = crate::Page::Arrange;
        crate::timeline_tools::show(&mut s, crate::timeline_tools::Tool::Sounds);
        let mut rt = Runtime::new(
            s,
            |s: &Studio, cx: &mut Cx<Studio>| {
                let (w, h) = cx.window_size();
                view(s, &Palette::new(s.style, 1280., 720., 1.), w, h)
            },
            (1024., 266.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("sounds-add");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
        let before = rt.state.song.doc().clone();
        for key in ["sounds-auto", "sounds-bank-lead", "sounds-search"] {
            rt.click(key);
            rt.frame(0.016);
        }
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("sounds-preset-thin-line"));
        let (x, y) = rt.find("sounds-preset-thin-line").unwrap();
        rt.wheel_xy(x, y, 0., -32.);
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("sounds-preset-porch-light"));
        rt.click("sounds-dense");
        rt.frame(0.016);
        assert!(rt.state.browser.sounds.dense);
        assert!(rt.find("sounds-title").is_none());
        rt.set_viewport((1440., 420.), 1.);
        rt.frame(0.016);
        rt.click("sounds-dense");
        rt.frame(0.016);
        assert!(rt.find("sounds-key-60").is_some());
        assert!(rt.find("sounds-key-36").is_none());
        rt.click("sounds-perform");
        rt.frame(0.016);
        rt.update(|s, _| crate::performance_take::record(s));
        rt.frame(0.016);
        assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);
        assert!(rt.find("sounds-title").is_none());
        assert_eq!(rt.state.browser.sounds.current, Some("Porch Light"));
        for (id, expected) in [
            ("sounds-destination", "Recording MIDI · Track 02  Ballast"),
            ("sounds-status", "Output off"),
        ] {
            assert!(
                rt.elements().iter().any(|e| !e.exiting
                    && e.key.as_deref() == Some(id)
                    && e.text
                        .as_deref()
                        .is_some_and(|text| text.contains(expected))),
                "{id}"
            );
        }
        assert!(!rt.state.browser.preview.playback_pending());
        assert!(rt.state.browser.selected_forge.is_none());
        assert!(!rt.state.midiin.monitor);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn midi_take_and_review_show_only_the_destination_at_both_sizes() -> anyhow::Result<()> {
        use rizzdaw_rune::controller::monitor::Input;

        for size in [(1024., 576.), (1440., 900.)] {
            let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let path = crate::Controller::create(&dir.path().join("Take.rizz"))?;
            let mut song = crate::Score::load(&path, true)?;
            let track = song.ctl.add_live_forge_track("Gold Finch")?;
            song.reindex();
            let mut s = Studio::new(song);
            s.paths.local = dir.path().join("profile");
            s.browser = crate::browser::State::new(dir.path());
            s.ui_zoom = 1.;
            s.layout.bottom_open = false;
            s.select_track(1);
            assert!(s.null && s.browser.sounds.is_current("Ballast"));
            let before = s.song.doc().clone();
            let mut rt =
                crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
                    .headless_runtime(size, Env::new(true, 1.));
            rt.window_focus(true);
            rt.frame(0.);
            for (action, state) in [
                ("arrange-midi-take", "Recording MIDI"),
                ("arrange-midi-stop", "MIDI review"),
            ] {
                rt.click(action);
                rt.frame(0.016);
                rt.settle_all();
                let elements = rt.elements();
                let text = |id: &str| {
                    elements
                        .iter()
                        .find(|e| !e.exiting && e.key.as_deref() == Some(id))
                        .and_then(|e| e.text.as_deref())
                        .unwrap_or_else(|| panic!("missing {id} at {size:?}"))
                };
                assert_eq!(
                    text("sounds-destination"),
                    format!("{state} · Track 02  Gold Finch")
                );
                assert!(rt.find("sounds-title").is_none());
                assert!(!elements.iter().any(
                    |e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("Ballast"))
                ));
                assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
                if rt.state.performance_take.recording() {
                    assert!(rt.find("take-key-60").is_some());
                    let keys = rt.presented("take-instrument").unwrap().0;
                    assert!((90.0..=160.0).contains(&keys[3]), "{keys:?}");
                    assert!(rt.presented("arrangement").unwrap().0[3] >= 186.);
                    assert!(rt.find("take-keep-edit").is_none());
                    crate::performance_take::accept(
                        &mut rt.state,
                        track,
                        Instant::now(),
                        &[Input::NoteOn {
                            sample: 0,
                            channel: 0,
                            pitch: 60,
                            note_id: 60,
                            velocity: 0.75,
                        }],
                    );
                } else {
                    assert!(rt.find("take-review-notes").is_some());
                    assert!(rt.find("arrange-midi-keep").is_some());
                    assert!(rt.find("take-keep-edit").is_some());
                    let mut edge = 0.;
                    let top = rt.presented("arrange-midi-keep").unwrap().0[1];
                    for action in [
                        "arrange-midi-keep",
                        "take-keep-edit",
                        "arrange-midi-retake",
                        "take-cancel",
                    ] {
                        let [x, y, w, _] = rt.presented(action).unwrap().0;
                        assert!(x >= edge && x + w <= size.0 && y == top, "{action}");
                        edge = x + w;
                    }
                    let status = text("sounds-status");
                    assert!(status.contains("Keep adds a MIDI clip"));
                    assert!(status.contains("Keep & edit also opens the piano roll"));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn ten_rapid_changes_keep_only_the_final_render_and_never_arm_input() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Rapid.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.browser = crate::browser::State::new(dir.path());
        let before = s.song.doc().clone();
        let revision = s.song.ctl.document_revision();
        let history = s.song.ctl.undo_stack().undo_len();
        let start = Instant::now();
        let presets = [
            "Ballast",
            "Copper Kite",
            "Live Wire",
            "Arc Lamp",
            "Cloud Map",
            "Floor Pillow",
            "Intake",
            "Thin Line",
            "Old Radio",
            "Paper Halo",
        ];
        for name in presets {
            audition(&mut s, rizz_dsp::forge::presets::find(name).unwrap());
            assert!(!s.browser.preview.playback_pending());
            assert!(!s.midiin.input.connected() && !s.midiin.monitor);
        }
        let preview = &mut s.browser.preview;
        while preview.is_busy() {
            assert!(start.elapsed() < Duration::from_secs(15));
            preview.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        let final_render = preview.current().expect("latest preset rendered");
        assert!(
            final_render
                .key
                .path
                .starts_with("forge-presets/Paper Halo")
        );
        assert!(final_render.key.path.ends_with("60"));
        assert!(
            final_render
                .audio
                .channel(0)
                .iter()
                .any(|v| v.abs() > 0.001)
        );
        eprintln!("Ten requests to final PCM: {:?}", start.elapsed());
        // Arm a cached preview without ever committing playback to an output.
        s.null = false;
        s.null_explicit = false;
        play(&mut s, "Paper Halo", 60);
        assert!(s.browser.preview.playback_pending());
        stop(&mut s);
        assert!(!s.browser.preview.playback_pending());
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
        assert_eq!(s.song.ctl.document_revision(), revision);
        assert_eq!(s.song.ctl.undo_stack().undo_len(), history);
        Ok(())
    }

    #[test]
    fn sounds_add_perform_and_monitor_are_distinct_explicit_actions() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Monitor.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.page = crate::Page::Arrange;
        s.browser = crate::browser::State::new(dir.path());
        crate::timeline_tools::show(&mut s, crate::timeline_tools::Tool::Sounds);
        let size = (1280., 720.);
        let mut rt =
            crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
                .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        rt.click("sounds-bank-lead");
        rt.frame(0.016);
        rt.click("sounds-preset-copper-kite");
        rt.frame(0.016);
        rt.click("sounds-add");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
        assert!(rt.find("sounds-monitor").is_none());
        let track = rt.state.song.doc().clone();
        let a = KeyEvent::from(Key::Text("a".into()));
        rt.key(a.clone());
        rt.frame(0.016);
        assert_eq!(activity(&rt.state).as_deref(), Some("Copper Kite: C4"));
        rt.key_up(a);
        rt.frame(0.016);
        assert!(activity(&rt.state).is_none());
        let mut writer = rt.state.midiin.input.inject("Synthetic keys");
        rt.frame(0.016);
        assert!(!rt.state.midiin.monitor);
        rt.click("sounds-monitor");
        rt.frame(0.016);
        assert!(crate::midiin::monitoring(&rt.state));
        writer.receive(0, &[0x90, 67, 90], Instant::now());
        rt.frame(0.016);
        assert_eq!(activity(&rt.state).as_deref(), Some("Copper Kite: G4"));
        writer.receive(0, &[0xb0, 64, 127], Instant::now());
        writer.receive(0, &[0x80, 67, 0], Instant::now());
        rt.frame(0.016);
        assert_eq!(
            activity(&rt.state).as_deref(),
            Some("Copper Kite: G4 (pedal)")
        );
        rt.click("sounds-monitor");
        rt.frame(0.016);
        assert!(!rt.state.midiin.monitor && !rt.state.midiin.input.recording());
        assert!(activity(&rt.state).is_none());
        assert!(std::sync::Arc::ptr_eq(&track, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn every_factory_sound_has_one_identity_and_a_playable_octave() {
        let mut keys = std::collections::HashSet::new();
        for bank in banks() {
            let rows = State {
                bank,
                ..Default::default()
            }
            .results();
            assert!(!rows.is_empty(), "{bank}");
            for row in rows {
                assert_eq!(row.bank, bank);
                assert!(keys.insert(row_key(row)), "{}", row.name);
                assert!(
                    row.key_range[0] <= base_note(row) && base_note(row) + 12 <= row.key_range[1]
                );
            }
        }
        assert_eq!(keys.len(), rizz_dsp::forge::presets::ALL.len());
    }

    #[test]
    fn blank_browses_twelve_factory_sounds_then_adds_one_searched_track() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Browse.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.browser = crate::browser::State::new(dir.path());
        s.page = crate::Page::Arrange;
        crate::timeline_tools::show(&mut s, crate::timeline_tools::Tool::Sounds);
        let before = s.song.doc().clone();
        let revision = s.song.ctl.document_revision();
        let depth = s.song.ctl.undo_stack().undo_len();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| {
                view(s, &Palette::new(s.style, 1280., 720., 1.), 900., 150.)
            },
            (900., 150.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        for i in 0..3 {
            assert!(rt.find(&format!("sounds-bass-{i}")).is_some());
        }
        rt.click("sounds-bank-lead");
        rt.frame(0.016);
        rt.click("sounds-search");
        // Only six results fit at this size. Crossing pages must reveal and
        // focus the actual preset, not reuse the old slot's identity.
        for (i, name) in [
            "Copper Kite",
            "Thin Line",
            "Porch Light",
            "Paper Halo",
            "Old Radio",
            "Arc Lamp",
            "Market Cry",
            "Scoreboard",
            "Slalom",
            "Night Ferry",
            "Lucky Coin",
            "Rivet Gun",
        ]
        .into_iter()
        .enumerate()
        {
            key(&mut rt, if i == 0 { Key::Down } else { Key::Right });
            assert_eq!(rt.state.browser.selected_forge, Some(name));
            let id = row_key(rizz_dsp::forge::presets::find(name).unwrap());
            assert_eq!(rt.presented_focus_key(), Some(id.as_str()));
            let preview = &mut rt.state.browser.preview;
            let deadline = Instant::now() + Duration::from_secs(15);
            while preview.is_busy() {
                assert!(Instant::now() < deadline, "{name} preview timed out");
                preview.poll();
                std::thread::sleep(Duration::from_millis(5));
            }
            let data = preview.current().expect("real factory render");
            assert!(
                data.key
                    .path
                    .starts_with(std::path::Path::new("forge-presets").join(name))
            );
            assert!(data.audio.channel(0).iter().any(|x| x.abs() > 0.001));
            assert!(!preview.is_playing() && !preview.playback_pending());
        }
        rt.click("sounds-search");
        key(&mut rt, Key::Text("cloud map".into()));
        assert_eq!(rt.presented_focus_key(), Some("sounds-search"));
        assert!(rt.find("sounds-reset").is_some());
        assert!(rt.find("sounds-add").is_none());
        assert!(rt.state.browser.selected_forge.is_none());
        rt.click("sounds-bank-pad");
        rt.frame(0.016);
        rt.click("sounds-preset-cloud-map");
        rt.frame(0.016);
        assert_eq!(rt.state.browser.selected_forge, Some("Cloud Map"));
        assert!(rt.state.browser.search.text.is_empty());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        rt.click("sounds-add");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
        let s = &mut rt.state;
        assert_eq!(s.song.doc().tracks().len(), before.tracks().len() + 1);
        let track = &s.song.doc().tracks()[s.track];
        assert_eq!(track.name(), "Cloud Map");
        assert!(track.clips().is_empty() && rizzdaw_rune::controller::forge::live_midi(track));
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(s.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
        Ok(())
    }

    #[test]
    fn blank_arrangement_renders_a_bass_key_without_history_or_output() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Sounds.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.browser = crate::browser::State::new(dir.path());
        s.page = crate::Page::Arrange;
        s.track = usize::MAX; // No usable target even though the blank template has an audio lane.
        let before = s.song.doc().clone();
        let revision = s.song.ctl.document_revision();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| {
                view(s, &Palette::new(s.style, 1280., 720., 1.), 240., 144.)
            },
            (240., 144.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        for note in 36..=48 {
            assert!(rt.find(&format!("sounds-key-{note}")).is_some());
        }
        rt.click("sounds-bass-1");
        rt.frame(0.016);
        rt.click("sounds-key-37");
        let s = &mut rt.state;
        assert_eq!(s.browser.selected_forge, Some("Intake"));
        let preview = &mut s.browser.preview;
        assert!(!preview.playback_pending());
        let deadline = Instant::now() + Duration::from_secs(15);
        while preview.is_busy() {
            assert!(Instant::now() < deadline, "Forge preview timed out");
            preview.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        let data = preview.current().expect("real factory render");
        assert!(data.key.path.ends_with("37"));
        assert!(data.audio.channel(0).iter().any(|x| x.abs() > 0.001));
        assert!(!preview.is_playing() && !preview.playback_pending());
        // Simulate an allowed gesture without ever committing to a device.
        // Replaying the cached key must arm it; Stop must revoke that intent.
        s.null = false;
        s.null_explicit = false;
        play(s, "Intake", 37);
        assert!(s.browser.preview.playback_pending());
        stop(s);
        assert!(!s.browser.preview.playback_pending());
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
        assert_eq!(s.song.ctl.document_revision(), revision);
        assert!(!s.song.ctl.undo_stack().is_dirty());
        Ok(())
    }
}
