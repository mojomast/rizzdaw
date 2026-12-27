//! Two independent surfaces: factory audition and the selected instrument.

use super::{
    El, Grid, Palette, Preset, State, Studio, Tx, activity, add_button, bank_label, banks,
    base_note, browse, choose_bank, controls, el, keyboard, monitor_button, note_name, pager,
    perform, playable, reset, result, row_key, search_bar, status,
};
use crate::browser_forge::key_range_name;

pub(super) fn density(sounds: &State, p: &Palette) -> El {
    p.control("sounds-dense", "Dense", 64., sounds.dense, |_| {})
        .role("switch")
        .checked(sounds.dense)
        .label("Dense preset grid")
        .help(if sounds.dense {
            "Restore the standard layout · show sound details when space allows"
        } else {
            "Show more presets in a compact grid"
        })
        .on_press(|s: &mut Studio, tx: &mut Tx| {
            if tx.key_repeat() {
                return;
            }
            let sounds = &mut s.browser.sounds;
            sounds.dense = !sounds.dense;
            sounds.wheel = 0.;
            // Reflow around the selection without replaying its preview.
            let rows = sounds.results();
            if let Some(row) = rows.get(sounds.index(&rows)) {
                tx.focus_when_shown(row_key(row), true);
            }
            tx.instant();
        })
        .press_on_return()
        .h(26. * p.scale)
}

fn categories(sounds: &State, p: &Palette, width: f32, height: f32) -> El {
    let u = p.scale;
    let banks = banks();
    let heading = if height >= 248. { 32. } else { 0. };
    let step = ((height - heading) / (banks.len() + 1) as f32).min(36.);
    let mut rail = el()
        .role("group")
        .label("Sound categories")
        .size(width * u, height * u)
        .fill(p.tokens.raised)
        .radius(8. * u);
    if heading > 0. {
        rail = rail.child(
            p.label("Category", 12., 600., p.dim)
                .absolute(12. * u, 8. * u),
        );
    }
    for (index, bank) in std::iter::once("").chain(banks).enumerate() {
        let selected = sounds.bank == bank;
        let label = bank_label(bank);
        let name = if bank.is_empty() {
            "All categories"
        } else {
            bank
        };
        let fill = if selected {
            p.panel.mix(p.accent, 0.2)
        } else {
            p.tokens.raised
        };
        rail = rail.child(
            el().key(format!("sounds-bank-{}", label.to_ascii_lowercase()))
                .role("radio")
                .checked(selected)
                .label(name)
                .help(format!("{name} · ↓ focuses the selected preset"))
                .focusable(true)
                .focus_ring(2., -1., p.accent)
                .size(width * u, step * u)
                .radius(4. * u)
                .fill(fill)
                .hover_fill(fill.mix(p.accent, 0.12))
                .on_press(move |s: &mut Studio, _: &mut Tx| choose_bank(s, bank))
                .press_on_return()
                .child(
                    p.label(label, 12., 600., if selected { p.accent } else { p.ink })
                        .absolute(12. * u, (step - 16.) * 0.5 * u),
                )
                .absolute(0., (heading + index as f32 * step) * u),
        );
    }
    rail
}

fn library(
    s: &Studio,
    p: &Palette,
    width: f32,
    height: f32,
    rows: &[&'static Preset],
    current: usize,
) -> El {
    let sounds = &s.browser.sounds;
    let u = p.scale;
    let rail = if width >= 480. { 112. } else { 88. };
    let x = rail + 8.;
    let list = width - x;
    let room = height - 76.;
    let page = (room / 28.).floor().max(1.) as usize;
    let grid = Grid { columns: 1, page };
    let first = current / page * page;
    let step = room / page as f32;
    let last = (first + page).min(rows.len());
    let mut count = if list >= 360. && last > 0 {
        format!("{}–{last} of {}", first + 1, rows.len())
    } else {
        format!("{}/{}", (current + 1).min(rows.len()), rows.len())
    };
    if last > 0 && list >= 456. {
        count.push_str("   ·   ↑↓ Browse   / Search   F Star");
    } else if last > 0 && list >= 364. {
        count.push_str("  ·  ↑↓ Browse");
    }
    let panel = el()
        .size(width * u, height * u)
        .role("group")
        .label("Preset library")
        .child(
            p.label("Sounds", 15., 670., p.ink)
                .absolute(4. * u, 12. * u),
        )
        .child(search_bar(s, p, width - 144.).absolute(72. * u, 8. * u))
        .child(density(sounds, p).absolute((width - 64.) * u, 8. * u))
        .child(categories(sounds, p, rail, height - 44.).absolute(0., 44. * u))
        .child(controls::collections(sounds, p).absolute(x * u, 44. * u))
        .child(
            p.label(count, 11., 550., p.dim)
                .size((list - 234.) * u, 16. * u)
                .max_lines(1)
                .truncate()
                .absolute((x + 172.) * u, 50. * u),
        )
        .child(pager(p, rows, first, page).absolute((width - 56.) * u, 44. * u));
    if rows.is_empty() {
        return panel.child(reset(sounds, p, list).absolute(x * u, 80. * u));
    }
    let mut results = el()
        .role("group")
        .label("Matching presets")
        .size(list * u, room * u)
        .radius(6. * u)
        .fill(p.bg)
        .on_wheel(move |s: &mut Studio, ev, tx| {
            if ev.dx.abs() > ev.dy.abs() || !ev.mods.is_empty() {
                return false;
            }
            // Keep wheel gestures away from a take or focused track keyboard.
            if ev.cancelled
                || s.performance_take.active()
                || s.record.active()
                || tx.focus_within("sounds-perform")
            {
                return true;
            }
            let state = &mut s.browser.sounds;
            state.wheel -= ev.ticks.unwrap_or(ev.dy / (step * u));
            let delta = state.wheel.trunc() as isize;
            state.wheel -= delta as f32;
            if delta != 0 {
                let rows = state.results();
                let index = state.index(&rows);
                let next = index
                    .saturating_add_signed(delta)
                    .min(rows.len().saturating_sub(1));
                if next != index
                    && let Some(row) = rows.get(next)
                {
                    let focused = tx.focused().is_some_and(|id| {
                        id.starts_with("sounds-bass-") || id.starts_with("sounds-preset-")
                    });
                    browse(s, row);
                    if focused {
                        tx.focus_when_shown(row_key(row), true);
                    }
                    tx.instant();
                }
            }
            true
        });
    for (slot, &item) in rows[first..last].iter().enumerate() {
        results = results.child(
            result(
                sounds,
                p,
                grid,
                item,
                first + slot == current,
                [list, step - 1.],
            )
            .absolute(0., slot as f32 * step * u),
        );
    }
    panel.child(results.absolute(x * u, 76. * u))
}

// Audio and external MIDI takes can outlive the track selection. Only the
// performance recorder retires recording when the keyboard target changes.
fn capture(s: &Studio) -> Option<String> {
    let (mode, owner) = if s.record.active() {
        ("Audio take", s.record.take_owner())
    } else if s.midiin.active() {
        let mode = if s.midiin.input.recording() {
            "Recording MIDI input"
        } else {
            "MIDI take"
        };
        (mode, s.midiin.take_owner())
    } else {
        return None;
    };
    let tracks = s.song.doc().tracks();
    let target = owner.and_then(|id| tracks.iter().enumerate().find(|(_, t)| t.id() == id));
    Some(match target {
        Some((i, track)) => format!("{mode} · Track {:02} · {}", i + 1, track.name()),
        None => mode.into(),
    })
}

fn keyboard_target(s: &Studio, held: Option<String>) -> String {
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return "No track selected · Add as new track to play".into();
    };
    let mode = if s.performance_take.recording() {
        "Recording MIDI · Track"
    } else if track.mute() {
        "Muted track"
    } else if held.is_some() && !crate::preview_allowed(s) {
        "Notes · Track"
    } else if held.is_some() {
        "Playing track"
    } else {
        "Selected track"
    };
    let target = held.unwrap_or_else(|| track.name().to_owned());
    format!("{mode} {:02} · {target}", s.track + 1)
}

fn patch_label(track: &rizz_core::Track) -> Option<String> {
    rizzdaw_rune::controller::forge::instrument_name(track)
        .filter(|name| name != track.name())
        .map(|name| format!("Forge: {name}"))
}

pub(super) fn destination(s: &Studio, held: Option<String>) -> String {
    capture(s).unwrap_or_else(|| {
        let target = keyboard_target(s, held);
        match playable(s).and_then(patch_label) {
            Some(patch) => format!("{target} · {patch}"),
            None => target,
        }
    })
}

fn track_strip(s: &Studio, p: &Palette, width: f32, preset: Option<&'static str>) -> El {
    let u = p.scale;
    let recording = s.performance_take.recording() || s.midiin.input.recording();
    let held = activity(s);
    let ink = if recording {
        p.tokens.danger
    } else if held.is_some() {
        p.accent
    } else {
        p.ink
    };
    let mut strip = el()
        .size(width * u, 34. * u)
        .role("group")
        .label("Instrument track")
        .fill(if recording {
            p.panel.mix(ink, 0.09)
        } else {
            p.bg
        })
        .radius(6. * u);
    let mut end = width;
    let instrument = playable(s);
    if let Some(track) = instrument {
        let size = if width < 448. || (width < 540. && s.midiin.input.connected()) {
            48.
        } else {
            128.
        };
        end -= size + 4.;
        if s.midiin.input.connected() {
            let monitor = if width < 460. { 48. } else { 76. };
            end -= monitor + 4.;
            strip =
                strip.child(monitor_button(s, p, monitor, track.id()).absolute(end * u, 4. * u));
        }
        strip = strip.child(
            perform(p, track, size)
                .help(format!(
                    "Focus here to play {} · A W S E D F T G Y H U J K · C4–C5. Move focus to release.",
                    track.name()
                ))
                .absolute((width - size - 4.) * u, 4. * u),
        );
    }
    if let Some(preset) = preset {
        end -= 86.;
        strip = strip.child(controls::replace_button(s, p, preset).absolute(end * u, 4. * u));
    }
    let target = keyboard_target(s, held);
    let (caption, detail) = match capture(s) {
        Some(take) => (take, instrument.map(|_| target)),
        None => (target, instrument.and_then(patch_label)),
    };
    let both = detail.is_some();
    let label_width = (end - 20.) * u;
    if let Some(detail) = detail {
        strip = strip.child(
            p.label(&detail, 11., 600., p.dim)
                .key("sounds-track-detail")
                .help(detail)
                .size(label_width, 16. * u)
                .max_lines(1)
                .truncate()
                .absolute(12. * u, 17. * u),
        );
    }
    strip.child(
        p.label(&caption, if both { 11. } else { 13. }, 620., ink)
            .key("sounds-destination")
            .help(caption)
            .max_lines(1)
            .truncate()
            .size(label_width, if both { 16. } else { 18. } * u)
            .absolute(12. * u, if both { 1. } else { 8. } * u),
    )
}

// Use the same scoped words as the shared catalogue. Keep the resulting
// query editable and visible even when switching back to the dense grid.
fn tag(s: &Studio, p: &Palette, row: &Preset, field: &'static str, value: &str, width: f32) -> El {
    let term = value
        .split_whitespace()
        .map(|word| format!("{field}:{word}"))
        .collect::<Vec<_>>()
        .join(" ");
    let query = &s.browser.sounds.search.text;
    let padded = format!(" {} ", query.trim());
    let needle = format!(" {term} ");
    let active = padded.contains(&needle);
    let next = if active {
        padded.replacen(&needle, " ", 1).trim().to_owned()
    } else {
        format!("{} {term}", query.trim()).trim_start().to_owned()
    };
    let name = row.name;
    let session = s.session_id;
    let generation = s.browser.sounds.generation;
    let help = if active {
        format!("Remove {field} filter: {value}")
    } else {
        format!("Filter by {field}: {value}")
    };
    p.control(&format!("sounds-tag-{field}"), value, width, active, |_| {})
        .label(&help)
        .help(help)
        .role("switch")
        .checked(active)
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if !tx.key_repeat()
                && session == s.session_id
                && generation == s.browser.sounds.generation
                && s.browser.sounds.is_current(name)
            {
                s.browser.sounds.search = rune::TextEdit::new(&next);
                super::refilter(s);
                tx.instant();
            }
        })
        .press_on_return()
        .h(24. * p.scale)
}

fn details(s: &Studio, p: &Palette, row: &Preset, width: f32, tall: bool) -> El {
    let u = p.scale;
    let range = key_range_name(row);
    let sync = row.rates.join(" · ");
    let summary = format!(
        "{} · {} · Range {range} · Sync {sync}",
        row.character, row.genre
    );
    let mut details = el()
        .role("group")
        .label(&summary)
        .size(width * u, if tall { 52. } else { 24. } * u);
    let step = if tall {
        width / 4.
    } else {
        (width * 0.28).min(144.)
    };
    for (i, (field, label, value)) in [
        ("character", "Character", row.character),
        ("genre", "Genre", row.genre),
    ]
    .into_iter()
    .enumerate()
    {
        let x = step * i as f32 * u;
        if tall {
            details = details.child(
                p.label(label, 11., 540., p.dim)
                    .absolute(x + 4. * u, 2. * u),
            );
        }
        details = details.child(
            tag(s, p, row, field, value, step - 6.).absolute(x, if tall { 22. * u } else { 0. }),
        );
    }
    details.child(
        p.label(format!("Range {range} · Sync {sync}"), 12., 550., p.dim)
            .key("sounds-details")
            .help(summary)
            .size((width - 2. * step) * u, 16. * u)
            .max_lines(1)
            .truncate()
            .absolute(2. * step * u, if tall { 26. } else { 4. } * u),
    )
}

fn overview(
    s: &Studio,
    p: &Palette,
    [width, height]: [f32; 2],
    row: &'static Preset,
    active: bool,
    pitch: Option<u8>,
) -> El {
    let u = p.scale;
    let tall = height >= 256.;
    let inner = width - 24.;
    let keys_y = if tall { 164. } else { 104. };
    let keys_h = height - keys_y - 44.;
    let allowed = crate::preview_allowed(s);
    let playing = pitch.filter(|_| s.browser.preview.is_playing() && allowed);
    let selected = s.browser.selected_path.is_none() && s.browser.selected_forge == Some(row.name);
    let preview = if selected {
        status(s, row, active, pitch)
    } else if allowed {
        "Click a key or use ← → then Enter".into()
    } else {
        controls::OUTPUT_OFF.into()
    };
    let preview_ink = if !allowed {
        p.tokens.warning
    } else if active {
        p.accent
    } else {
        p.dim
    };
    let base = base_note(row);
    let range = format!("{}–{}", note_name(base), note_name(base + 12));
    let status_x = 148.;
    // A pending or cached request doesn't mean this preset is sounding.
    let state = if playing.is_none() {
        "Preset preview"
    } else if s.browser.preview.volume() == 0. {
        "Preview muted"
    } else {
        "Previewing"
    };
    let (heading, hint_x) = if inner >= 456. {
        (format!("{state} · {}", bank_label(row.bank)), 154.)
    } else {
        (state.to_owned(), 100.)
    };
    let hint = if inner >= 448. {
        "Enter preview · P piano · X stop"
    } else {
        "Enter preview · X stop"
    };
    let heading_y = if tall { 12. } else { 8. } * u;
    el().role("group")
        .label(format!("Preset preview · {} · {}", row.name, row.bank))
        .size(width * u, height * u)
        .fill(p.tokens.raised)
        .radius(8. * u)
        .child(
            p.label(heading, 12., 600., p.accent)
            .key("sounds-preview-state")
            .help(format!("{state} · {} · {}. Previewing leaves your tracks unchanged.", row.name, row.bank))
            .size((hint_x - 4.) * u, 16. * u)
            .max_lines(1)
            .truncate()
            .absolute(12. * u, heading_y),
        )
        .child(
            p.label(hint, 11., 550., p.dim)
                .key("sounds-preview-shortcuts")
                .help("On a preset: Enter previews, P focuses the piano, X stops and returns to the selected preset.")
                .size((inner - 142. - hint_x) * u, 16. * u)
                .max_lines(1)
                .truncate()
                .absolute((12. + hint_x) * u, heading_y),
        )
        .child(
            p.label(row.name, if tall { 26. } else { 20. }, 680., p.ink)
                .key("sounds-title")
                .help(row.name)
                .max_lines(1)
                .truncate()
                .size((inner - 142.) * u, if tall { 36. } else { 26. } * u)
                .absolute(12. * u, if tall { 32. } else { 24. } * u),
        )
        .child(
            add_button(s, p, row.name, 134.)
                .h(32. * u)
                .absolute((width - 146.) * u, if tall { 28. } else { 12. } * u),
        )
        .child(details(s, p, row, inner, tall).absolute(12. * u, if tall { 76. } else { 52. } * u))
        .child(
            p.label(format!("Preview keys · {range}"), 12., 600., p.ink)
                .help(format!(
                    "Preview {} without changing a track. P focuses the piano · ← → choose a note · Enter previews · X stops and returns.",
                    row.name
                ))
                .size((status_x - 8.) * u, 16. * u)
                .max_lines(1)
                .truncate()
                .absolute(12. * u, (keys_y - 20.) * u),
        )
        .child(
            p.label(&preview, 12., 600., preview_ink)
                .key("sounds-status")
                .help(if selected && !allowed {
                    format!("{preview} · Settings → Retry output")
                } else {
                    preview
                })
                .size((inner - status_x) * u, 16. * u)
                .max_lines(1)
                .truncate()
                .absolute((12. + status_x) * u, (keys_y - 20.) * u),
        )
        .child(keyboard(p, row, inner * u, keys_h * u, playing).absolute(12. * u, keys_y * u))
        .child(
            controls::footer(s, p, inner, row, None, active).absolute(12. * u, (height - 34.) * u),
        )
}

pub(super) fn view(
    s: &Studio,
    p: &Palette,
    [width, height]: [f32; 2],
    rows: &[&'static Preset],
    current: usize,
    active: bool,
    pitch: Option<u8>,
) -> El {
    let u = p.scale;
    let left = (width * 0.48).round();
    let right = width - left - 28.;
    let x = (left + 20.) * u;
    let panel = el()
        .size(width * u, height * u)
        .child(library(s, p, left, height - 8., rows, current).absolute(8. * u, 0.))
        .child(track_strip(s, p, right, rows.get(current).map(|row| row.name)).absolute(x, 4. * u));
    if let Some(&row) = rows.get(current) {
        panel.child(overview(s, p, [right, height - 52.], row, active, pitch).absolute(x, 44. * u))
    } else {
        panel.child(
            p.label("Choose a sound to preview it here", 14., 550., p.dim)
                .absolute(x + 12. * u, 84. * u),
        )
    }
}
