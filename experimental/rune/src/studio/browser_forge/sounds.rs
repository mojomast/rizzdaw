//! Arrangement's compact Sounds panel, mounted as a child of `browser`.
//! These are bounded factory previews, not held notes on a track monitor.

use super::{Palette, PreviewStatus, Studio, clear_preview, stop_preview};
use crate::browser_forge::{banks, filtered, note_name};
use rizz_dsp::forge::presets::Preset;
use rizz_vm::forge::keybed::{KEYBED_MINIMUM_WIDTH, keybed_frame};
use rune::{Color, El, Key, KeyEvent, TextEdit, TextStyle, Tx, el, text_input};

// Keep filters local: the regular Browser may be docked alongside Sounds.
#[derive(Default)]
pub(super) struct State {
    search: TextEdit,
    bank: &'static str,
}

const FEATURED: [&str; 3] = ["Ballast", "Intake", "Live Wire"];

impl State {
    fn results(&self) -> Vec<&'static Preset> {
        let mut rows = filtered(&self.search.text, self.bank, "", "", "");
        // Preserve the original quick picks, then factory order, without
        // duplicating a result or bypassing either filter.
        rows.sort_by_key(|row| featured(row).unwrap_or(FEATURED.len()));
        rows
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
    if s.browser.selected_path.is_none() && s.browser.selected_forge.is_some() {
        clear_preview(s);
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

// A preview belongs to the highlighted preset. Held notes belong to the
// selected track, even if the musician is browsing a different category.
fn activity(s: &Studio) -> Option<String> {
    let track = s.song.doc().tracks().get(s.track)?;
    let monitoring = crate::midiin::monitoring(s);
    let mut notes = Vec::new();
    let range = if monitoring { 0..=127 } else { 60..=72 };
    for pitch in range {
        let (down, sustained) = if monitoring {
            crate::midiin::key_state(s, pitch)
        } else {
            (false, false)
        };
        if down || crate::typing::held_pitch(s, pitch) {
            notes.push(note_name(pitch));
        } else if sustained {
            notes.push(format!("{} (pedal)", note_name(pitch)));
        }
        if notes.len() == 8 {
            break;
        }
    }
    (!notes.is_empty()).then(|| format!("{}: {}", track.name(), notes.join(" ")))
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
    fn navigate(self, s: &mut Studio, index: usize, event: &KeyEvent, tx: &mut Tx) -> bool {
        if !event.mods.is_empty() {
            return false;
        }
        let next = match event.key {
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
        let rows = s.browser.sounds.results();
        let next = next.min(rows.len().saturating_sub(1));
        if next != index
            && let Some(row) = rows.get(next)
        {
            audition(s, row);
            tx.focus_when_shown(row_key(row), true);
            tx.instant();
        }
        true
    }
}

fn search_key(s: &mut Studio, event: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused() != Some("sounds-search")
        || !event.mods.is_empty()
        || !matches!(event.key, Key::Down | Key::Enter)
    {
        return false;
    }
    if let Some(row) = s.browser.sounds.results().first() {
        audition(s, row);
        tx.focus_when_shown(row_key(row), true);
        tx.instant();
    }
    true
}

fn add(s: &mut Studio, name: &'static str, tx: &mut rune::Tx) {
    if s.record.active()
        || s.performance_take.active()
        || s.automation.active()
        || crate::forge::pending(s)
    {
        s.notice = "Finish the current take or draft before adding an instrument".into();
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
        s.select_track(index);
        s.reveal_track();
        tx.focus_when_shown("sounds-perform", true);
        s.notice = format!("Added {name} · play A W S E D F T G Y H U J K");
    }
}

fn play(s: &mut Studio, preset: &'static str, pitch: u8) {
    // Clear the previous row's ownership and seek position. This also lets
    // an identical key retrigger from the cache after Stop or output loss.
    clear_preview(s);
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
    if s.browser.selected_path.is_none() && s.browser.selected_forge.is_some() {
        stop_preview(s);
    }
}

fn status(s: &Studio, row: &Preset, active: bool, pitch: Option<u8>) -> String {
    let preview = &s.browser.preview;
    let preset = row.name;
    if s.browser.selected_path.is_some() || s.browser.selected_forge != Some(preset) {
        return format!(
            "{preset} · {} · {} · Choose a sound or play a key",
            row.bank, row.character
        );
    }
    match preview.status() {
        PreviewStatus::Failed(error) => error.clone(),
        PreviewStatus::Loading(_) => format!("Rendering {preset}…"),
        _ => {
            let state = if let Some(error) = preview.playback_error() {
                error
            } else if !crate::preview_allowed(s) {
                "Output off"
            } else if preview.is_playing() {
                if preview.looping() {
                    "Looping"
                } else {
                    "Playing"
                }
            } else if active {
                "Starting…"
            } else {
                "Ready"
            };
            format!(
                "{state} · {preset} · {}",
                pitch.map(note_name).unwrap_or_default()
            )
        }
    }
}

/// Width and height are host points. Reserve at least 240 × 144 at scale 1.
pub(crate) fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let width = w / u;
    let inner = width - 16.;
    let wide = width >= 800.;
    let sounds = &s.browser.sounds;
    let rows = sounds.results();
    let selected = s
        .browser
        .selected_forge
        .filter(|_| s.browser.selected_path.is_none());
    let current = rows
        .iter()
        .position(|row| Some(row.name) == selected)
        .unwrap_or(0);
    let preview = &s.browser.preview;
    let active = selected.is_some() && (preview.is_playing() || preview.playback_pending());
    let columns = ((inner + 4.) / 140.).floor().max(3.) as usize;
    let lines = ((h / u - 150.) / 30.).floor().max(1.) as usize;
    let grid = Grid {
        columns,
        page: columns * lines,
    };
    let first = current / grid.page * grid.page;
    let count = rows.len();
    let search_x = if wide { 80. } else { 8. };
    let add_width = if width >= 400. { 106. } else { 44. };
    let add_x = width - 64. - add_width;
    let connected = s.midiin.input.connected();
    let monitor_space = if connected { 88. } else { 0. };
    let search_end = if wide {
        add_x - 322. - monitor_space
    } else {
        add_x - 6.
    };
    let mut panel = el()
        .key("sounds")
        .role("group")
        .label("Sounds · Forge factory presets")
        .size(w, h)
        .fill(p.panel)
        .on_key_preview(search_key)
        .child(
            text_input(&sounds.search, TextStyle::new(12. * u, 500.))
                .key("sounds-search")
                .label("Search Forge factory sounds")
                .help("Search names, genres and tags · Enter or ↓ previews the first match")
                .single_line()
                .placeholder(
                    if wide {
                        "Search sounds, genres, tags"
                    } else {
                        "Search sounds"
                    },
                    p.dim,
                )
                .size((search_end - search_x) * u, 26. * u)
                .padding(5. * u)
                .color(p.ink)
                .fill(p.bg)
                .radius(4. * u)
                .focus_ring(1., 1., p.accent)
                .on_edit(|s: &mut Studio| &mut s.browser.sounds.search)
                .on_input_change(|s: &mut Studio, _| refilter(s))
                .absolute(search_x * u, 5. * u),
        );
    let categories = banks();
    if wide {
        panel = panel.child(
            p.label("Sounds", 13., 650., p.ink)
                .absolute(8. * u, 10. * u),
        );
        let step = (inner + 4.) / (categories.len() + 1) as f32;
        for (index, bank) in std::iter::once("").chain(categories).enumerate() {
            let label = bank_label(bank);
            panel = panel.child(
                p.control(
                    &format!("sounds-bank-{}", label.to_ascii_lowercase()),
                    label,
                    step - 4.,
                    sounds.bank == bank,
                    move |s| choose_bank(s, bank),
                )
                .label(if bank.is_empty() {
                    "All factory sounds"
                } else {
                    bank
                })
                .press_on_return()
                .h(26. * u)
                .absolute((8. + index as f32 * step) * u, 35. * u),
            );
        }
    } else {
        let next_index = categories
            .iter()
            .position(|&bank| bank == sounds.bank)
            .map_or(0, |i| i + 1);
        let next = categories.get(next_index).copied().unwrap_or("");
        panel = panel.child(
            p.control(
                "sounds-bank",
                bank_label(sounds.bank),
                74.,
                false,
                move |s| choose_bank(s, next),
            )
            .help(format!("Next category: {}", bank_label(next)))
            .press_on_return()
            .h(26. * u)
            .absolute(8. * u, 35. * u),
        );
    }
    let (pager_x, pager_y) = if wide {
        (search_end + 6., 5.)
    } else {
        (86., 35.)
    };
    for (key, label, offset, start) in [
        ("sounds-prev", "‹", 0., first.saturating_sub(grid.page)),
        ("sounds-next", "›", 30., first + grid.page),
    ] {
        let target = rows.get(start).copied().filter(|_| start != first);
        let help = if offset == 0. {
            "Previous page"
        } else {
            "Next page"
        };
        panel = panel.child(
            p.control(key, label, 26., false, move |s| {
                if let Some(row) = target {
                    audition(s, row);
                }
            })
            .label(help)
            .help(help)
            .disabled(target.is_none())
            .press_on_return()
            .h(26. * u)
            .absolute((pager_x + offset) * u, pager_y * u),
        );
    }
    let position = if wide {
        format!("{} / {count} sounds", (current + 1).min(count))
    } else {
        format!(
            "{}/{}",
            first / grid.page + usize::from(count > 0),
            count.div_ceil(grid.page)
        )
    };
    if !connected || width >= 300. {
        panel = panel.child(
            p.label(position, 11., 550., p.dim)
                .absolute((pager_x + 60.) * u, (pager_y + 6.) * u),
        );
    }
    if let Some(track) = s.song.doc().tracks().get(s.track).filter(|track| {
        rizzdaw_rune::controller::forge::live_midi(track)
            && track.native_instrument().is_some_and(|slot| slot.enabled)
            && !rizz_engine::freeze::is_frozen(track)
    }) {
        let (label, size) = if width >= 350. + monitor_space {
            ("Play track · A–K", 142.)
        } else {
            ("A–K", 44.)
        };
        let x = if wide {
            add_x - size - 6.
        } else {
            width - size - 8.
        };
        if connected {
            let monitor_width = if width >= 350. { 82. } else { 38. };
            panel = panel.child(
                monitor_button(s, p, monitor_width, track.id())
                    .absolute((x - monitor_width - 6.) * u, pager_y * u),
            );
        }
        panel = panel.child(
            p.control("sounds-perform", label, size, false, |_| {})
                .on_press(|s: &mut Studio, tx: &mut rune::Tx| {
                    stop(s);
                    tx.focus("sounds-perform", true);
                    s.notice = "Typing plays the selected track · move focus to release".into();
                })
                .label(format!(
                    "Play {} with computer keys A through K",
                    track.name()
                ))
                .press_on_return()
                .h(26. * u)
                .absolute(x * u, pager_y * u),
        );
    }
    panel = panel.child(
        p.control("sounds-stop", "Stop", 50., active, stop)
            .label("Stop factory sound preview")
            .help("Stop this preview. Live track monitoring stays separate.")
            .press_on_return()
            .h(26. * u)
            .absolute(w - 58. * u, 5. * u),
    );
    let Some(&row) = rows.get(current) else {
        return panel.child(
            p.control(
                "sounds-reset",
                "No matches · Clear filters",
                inner,
                false,
                |_| {},
            )
            .on_press(|s: &mut Studio, tx: &mut Tx| {
                s.browser.sounds = State::default();
                refilter(s);
                tx.focus("sounds-search", true);
            })
            .press_on_return()
            .absolute(8. * u, 66. * u),
        );
    };
    let preset = row.name;
    let title = if width >= 400. { "Add to Song" } else { "Add" };
    panel = panel.child(
        p.control("sounds-add", title, add_width, false, |_| {})
            .on_press(move |s: &mut Studio, tx: &mut Tx| add(s, preset, tx))
            .label(format!("Add {preset} as a playable Forge track"))
            .press_on_return()
            .h(26. * u)
            .absolute(add_x * u, 5. * u),
    );
    let step = (inner + 4.) / columns as f32;
    for (slot, &item) in rows.iter().skip(first).take(grid.page).enumerate() {
        let index = first + slot;
        let chosen = current == index;
        let details = format!(
            "{} · {} · {} · {}",
            item.name, item.bank, item.genre, item.character
        );
        panel = panel.child(
            el().key(row_key(item))
                .role("button")
                .label(format!("Preview {details}"))
                .help(format!(
                    "{details} · Arrows browse · Enter previews · PgUp/PgDn change page"
                ))
                .focusable(true)
                .focus_ring(2., 1., p.accent)
                .size((step - 4.) * u, 26. * u)
                .radius(4. * u)
                .fill(if chosen { p.accent } else { p.grid })
                .hover_fill(if chosen {
                    p.ink
                } else {
                    p.grid.mix(p.accent, 0.35)
                })
                .on_press(move |s: &mut Studio, _: &mut Tx| audition(s, item))
                .press_on_return()
                .on_key(move |s: &mut Studio, event, tx| grid.navigate(s, index, event, tx))
                .child(
                    p.label(item.name, 12., 600., if chosen { p.bg } else { p.ink })
                        .max_lines(1)
                        .truncate()
                        .size((step - 16.) * u, 16. * u)
                        .absolute(6. * u, 5. * u),
                )
                .absolute(
                    (8. + (slot % columns) as f32 * step) * u,
                    (65. + (slot / columns) as f32 * 30.) * u,
                ),
        );
    }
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
    let status = activity(s).unwrap_or_else(|| status(s, row, active, pitch));
    panel = panel.child(
        p.label(&status, 11., 540., p.dim)
            .key("sounds-status")
            .help(status)
            .max_lines(1)
            .truncate()
            .size(inner * u, 16. * u)
            .absolute(8. * u, h - 20. * u),
    );

    // Use the shared one-octave geometry even in a wide panel. Render black
    // keys last so they own the overlapping hit targets just as in Forge.
    let octave = (base_note(row) / 12) as i8 - 1;
    let Ok(frame) = keybed_frame(KEYBED_MINIMUM_WIDTH, 300., octave) else {
        return panel;
    };
    let key_y = (65. + 30. * lines as f32) * u;
    let sx = inner * u / frame.keyboard_bounds.width;
    let sy = (h - key_y - 22. * u) / frame.keyboard_bounds.height;
    for key in frame.white_keys.iter().chain(&frame.black_keys) {
        let note = key.key;
        let name = note_name(note);
        let b = key.bounds;
        let height = b.height * sy;
        let fill = if active && pitch == Some(note) {
            p.accent
        } else if key.black {
            Color::BLACK.mix(p.panel, 0.25)
        } else {
            Color::WHITE.mix(p.panel, 0.12)
        };
        let mut cell = el()
            .key(format!("sounds-key-{note}"))
            .role("button")
            .label(format!("Preview {preset} {name}"))
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .size(b.width * sx - u, height)
            .radius(3. * u)
            .fill(fill)
            .hover_fill(fill.mix(p.accent, 0.4))
            .absolute(8. * u + b.x * sx, key_y)
            .press_on_return()
            .on_press(move |s: &mut Studio, _: &mut rune::Tx| play(s, preset, note));
        if !key.black && height >= 42. * u {
            cell = cell.child(
                p.label(name, 11., 600., Color::BLACK)
                    .absolute(5. * u, height - 17. * u),
            );
        }
        panel = panel.child(cell);
    }
    panel
}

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
