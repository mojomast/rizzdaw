//! Pointer keybed on the shared monitor: the VM contract owns key geometry,
//! note ownership and hold lifetimes; this host owns pixels, voice routing
//! and the note-id namespaces. Keybed input is editor-local audition — it
//! must never dirty the draft, enter undo or publish a document edit.
//!
//! Host-owned note ids live at 0x30000+ for pointer owners and 0x10000+ for
//! physical (typing) owners, staying distinct from the MIDI input namespace
//! (0x20000..0x207ff) so mixed releases retire exactly the right voice.

use crate::{Page, midiin, typing};
use rizz_vm::forge::keybed::{
    Keybed, KeybedIntent, KeybedOwner, KeybedPhysicalKey, KeybedPointerButton, keybed_view,
};
use rizzdaw_rune::controller::monitor::Input;
use rizzdaw_rune::design::{CAPTION, LABEL, Tokens};
use rune::{El, Key, KeyEvent, Phase, Tx, el, row, text};
use std::collections::BTreeMap;

use super::super::Studio;
use super::dock::Dock;
#[path = "keybed/face.rs"]
pub(crate) mod face;

/// The one pointer this host surfaces to the contract model. Rune drags
/// capture the mouse, so a single owner id is exact for mouse input; the
/// namespace separation from typing and MIDI happens at note-id translation.
const POINTER: u64 = 1;
const POINTER_NOTE_BASE: i32 = 0x30000;
const TYPING_NOTE_BASE: i32 = 0x10000;

fn band(owner: KeybedOwner) -> i32 {
    match owner {
        KeybedOwner::Pointer(_) => POINTER_NOTE_BASE,
        KeybedOwner::Physical(_) => TYPING_NOTE_BASE,
    }
}
#[derive(Default)]
pub struct State {
    model: Keybed,
    // Editing starts with the full control area. Keep the musician's choice
    // in each surface across mode changes and monitor resets.
    play_hidden: bool,
    edit_open: Option<bool>,
    /// Token to its opening pitch and host note id: contract NoteOff intents
    /// correlate by token alone, while engine releases need both. Two owners
    /// holding one pitch keep independent tokens, so mixed releases retire
    /// exactly the opening they belong to.
    opens: BTreeMap<u64, (u8, i32)>,
}

impl State {
    pub(super) fn expanded(&self, play: bool) -> bool {
        if play {
            !self.play_hidden
        } else {
            self.edit_open.unwrap_or(false)
        }
    }

    fn toggle(&mut self, play: bool) {
        if self.expanded(play) && (self.model.pedal() || !self.opens.is_empty()) {
            self.reset();
        }
        if play {
            self.play_hidden = !self.play_hidden;
        } else {
            self.edit_open = Some(!self.expanded(false));
        }
    }

    fn reset(&mut self) {
        self.model.blur();
        self.opens.clear();
    }

    /// Read-only contract model access for status surfaces and tests.
    pub fn model(&self) -> &Keybed {
        &self.model
    }

    /// Translate contract intents into monitor input events. Opens record
    /// their pitch/id pair first so a NoteOff in the very same batch still
    /// resolves exactly.
    fn translate(&mut self, intents: &[KeybedIntent]) -> Vec<Input> {
        let mut events = Vec::with_capacity(intents.len());
        for intent in intents {
            match *intent {
                KeybedIntent::NoteOn {
                    token,
                    owner,
                    key,
                    velocity,
                } => {
                    let base = band(owner);
                    let mut id = base + (token.0 % 0x8000) as i32;
                    // A long-lived key may span a complete token-band wrap.
                    while self.opens.values().any(|&(_, open)| open == id) {
                        id = base + (id - base + 1) % 0x8000;
                    }
                    self.opens.insert(token.0, (key, id));
                    events.push(Input::NoteOn {
                        sample: 0,
                        channel: 0,
                        pitch: key,
                        note_id: id,
                        velocity: velocity as f32 / 127.,
                    });
                }
                KeybedIntent::NoteOff { token } => {
                    if let Some((pitch, id)) = self.opens.remove(&token.0) {
                        events.push(Input::NoteOff {
                            sample: 0,
                            channel: 0,
                            pitch,
                            note_id: id,
                        });
                    }
                }
            }
        }
        events
    }
}

/// A pinned draft is never permission to perform on a different selection.
fn unavailable(s: &Studio, e: &super::editor::Editor) -> Option<&'static str> {
    let target = e.draft.target();
    if s.forge.picker.is_some() {
        Some("Close Browse to play")
    } else if e.compare.comparing() {
        Some("Leave Compare to play")
    } else if s.lost {
        Some("Audio device lost")
    } else if !e.writable(s, target) {
        Some("Keyboard unavailable")
    } else if s.page != Page::Devices
        && !s.forge_docked()
        && !crate::float::Panel::Devices.floated(s)
    {
        Some("Open Forge to play")
    } else {
        match s.song.doc().tracks().get(s.track) {
            Some(track) if track.id() == target.track => {
                (!super::model::live_midi(track)).then_some("No live MIDI · use Audition")
            }
            _ => Some("Select the bound track to play"),
        }
    }
}

pub(crate) fn eligible(s: &Studio) -> bool {
    s.forge
        .editor
        .as_ref()
        .is_some_and(|e| e.keybed.expanded(s.forge.playable) && unavailable(s, e).is_none())
}

fn accepts_input(s: &Studio, tx: &Tx) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::menu_open(s) {
        return false;
    }
    !crate::local_keyboard(s, tx)
        && !s.link.open
        && !s.menus.is_open()
        && !s.menus.access_keys_active()
        && s.menus.input_cutoff().is_none()
        && s.forge.controls.entry.is_none()
        && eligible(s)
}

pub(super) fn bind(panel: El) -> El {
    panel
        .chain_on_key(physical_down)
        .chain_on_key_up(physical_up)
        .chain_on_focus_within_change(|s: &mut Studio, within, _| {
            if !within && eligible(s) {
                typing::cancel(s);
            }
        })
}

/// A held letter belongs to this draft even when its controls change. Pointer
/// capture belongs to a particular key surface and cannot survive a remount.
pub(super) fn switch_mode(s: &mut Studio, play: bool) {
    if s.forge.playable == play {
        return;
    }
    let active = eligible(s);
    let keep = active
        && s.forge.editor.as_mut().is_some_and(|e| {
            let keys = &mut e.keybed;
            if keys
                .model
                .active_held_for_owner(KeybedOwner::Pointer(POINTER))
                .is_some()
            {
                return false;
            }
            // Open automatically only for the first held performance. An
            // explicit Hide always wins, even on the next mode change.
            if !play && keys.edit_open.is_none() && !keys.opens.is_empty() {
                keys.edit_open = Some(true);
            }
            keys.expanded(play)
        });
    if !keep && (s.forge.playable || active) {
        typing::cancel(s);
    }
    s.forge.playable = play;
}

/// The shared cancellation epoch retires the audio gates, including any
/// releases queued behind an install. Drop the corresponding UI owners too.
pub(crate) fn reset(s: &mut Studio) {
    if let Some(e) = &mut s.forge.editor {
        e.keybed.reset();
    }
}

pub(crate) fn replay(s: &Studio, events: &mut Vec<Input>) {
    if !eligible(s) {
        return;
    }
    let Some(e) = &s.forge.editor else { return };
    let kb = &e.keybed;
    for hold in kb.model.holds() {
        if let Some(&(pitch, note_id)) = kb.opens.get(&hold.token.0) {
            events.push(Input::NoteOn {
                sample: 0,
                channel: 0,
                pitch,
                note_id,
                velocity: f32::from(hold.velocity) / 127.,
            });
        }
    }
}

fn perform(s: &mut Studio, action: impl FnOnce(&mut Keybed) -> Vec<KeybedIntent>) {
    let Some(e) = &mut s.forge.editor else { return };
    let kb = &mut e.keybed;
    let intents = action(&mut kb.model);
    // Bound even a pedal held indefinitely. A panic/reset is safer than
    // silently losing a release from an oversized pedal-up batch.
    if kb.model.held_count() > 96 {
        typing::cancel(s);
        s.notice = "Keybed full · released held notes".into();
        return;
    }
    let events = kb.translate(&intents);
    if !events.is_empty() {
        typing::send(s, &events);
        typing::capture_original(s, typing::Origin::Keybed, &events);
    }
}

pub(super) fn key_down(s: &mut Studio, key: u8, tx: &mut Tx) {
    if accepts_input(s, tx) && typing::begin(s, tx) {
        perform(s, |model| {
            model
                .pointer_down(POINTER, key, KeybedPointerButton::Primary)
                .unwrap_or_default()
        });
    }
}

pub(super) fn key_up(s: &mut Studio) {
    perform(s, |model| {
        model.pointer_up(POINTER, KeybedPointerButton::Primary)
    });
}

fn key_cancel(s: &mut Studio) {
    perform(s, |model| model.pointer_cancel(POINTER));
}

pub(crate) fn physical_down(s: &mut Studio, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !accepts_input(s, tx)
        || event.mods.cmd
        || event.mods.ctrl
        || event.mods.alt
        || event.mods.logo
    {
        return false;
    }
    let Key::Text(t) = &event.key else {
        return false;
    };
    let Some(key) = (t.len() == 1)
        .then(|| t.as_bytes()[0])
        .and_then(physical_key)
    else {
        return false;
    };
    if !tx.key_repeat()
        && s.forge
            .editor
            .as_ref()
            .is_some_and(|e| e.keybed.model.physical_note(key).is_ok())
        && typing::begin(s, tx)
    {
        perform(s, |model| model.press_physical(key).unwrap_or_default());
    }
    true
}

pub(crate) fn physical_up(s: &mut Studio, event: &KeyEvent, _: &mut Tx) -> bool {
    let byte = match &event.key {
        Key::Text(t) if t.len() == 1 => t.as_bytes()[0],
        Key::Command(c) if c.is_ascii() => *c as u8,
        _ => return false,
    };
    let Some(key) = physical_key(byte) else {
        return false;
    };
    if !s.forge.editor.as_ref().is_some_and(|e| {
        e.keybed
            .model
            .active_held_for_owner(KeybedOwner::Physical(key))
            .is_some()
    }) {
        return false;
    }
    perform(s, |model| model.release_physical(key));
    true
}

// ---------------------------------------------------------------------------
// View: contract geometry rendered with host chrome. The shared frame lays
// out controls, keys and status in one coordinate system; pixels, colors
// and input routing stay here.

const HEADER: f32 = 40.;
const TOGGLE: f32 = 116.;
const MONITOR_HELP: &str = "Keys play the bound track through its effects. Cutoff, wavetable position, oscillator level and glide follow the draft. Use Audition for the full draft, or Apply to update the track.";

pub(super) fn required_height(width: f32, expanded: bool) -> f32 {
    if expanded {
        rizz_vm::forge::keybed::keybed_required_height(width, 4).unwrap_or(HEADER)
    } else {
        HEADER
    }
}

fn toggle(s: &Studio, e: &super::editor::Editor, t: Tokens, open: bool, dock: &Dock) -> El {
    let target = e.draft.target();
    let session = s.session_id;
    let play = s.forge.playable;
    let enabled =
        s.forge.picker.is_none() && !s.performance_take.active() && !super::control_edit_active(s);
    let name = if open {
        "Hide keyboard"
    } else {
        "Show keyboard"
    };
    let button = super::fx::button(
        t,
        "forge-keybed-toggle",
        name,
        TOGGLE,
        false,
        enabled,
        |_| {},
    )
    .expanded(open)
    .press_on_return()
    .preserve_focus_on_press(true)
    .help(if open {
        "Hide the keyboard and release held and sustained notes"
    } else {
        MONITOR_HELP
    });
    if !enabled {
        return button;
    }
    dock.button(button, "forge-keybed-toggle", move |s, tx| {
        if session != s.session_id
            || s.forge.playable != play
            || tx.key_repeat()
            || s.performance_take.active()
            || super::control_edit_active(s)
            || s.forge.picker.is_some()
            || !s
                .forge
                .editor
                .as_ref()
                .is_some_and(|e| e.draft.target() == target && e.keybed.expanded(play) == open)
        {
            return;
        }
        // Cancel before changing eligibility: invalidate cold replay, the
        // installed monitor and capture ownership in the same epoch.
        if open
            && (eligible(s)
                || s.forge
                    .editor
                    .as_ref()
                    .is_some_and(|e| !e.keybed.opens.is_empty()))
        {
            typing::cancel(s);
        }
        if let Some(e) = &mut s.forge.editor {
            e.keybed.toggle(play);
        }
        tx.instant();
    })
}

fn monitor_status(s: &Studio, problem: Option<&'static str>) -> (&'static str, bool) {
    if let Some(reason) = problem {
        (reason, true)
    } else if !crate::preview_allowed(s) {
        ("Output off · no speaker output", true)
    } else if s.song.doc().tracks().get(s.track).is_some_and(|t| t.mute()) {
        ("Track muted", true)
    } else if typing::warming(s) {
        ("Preparing monitor…", false)
    } else if typing::ready(s) {
        ("Monitor ready · track FX", false)
    } else {
        ("Monitor off", false)
    }
}

fn stepper(
    t: Tokens,
    control: &rizz_vm::forge::keybed::KeybedControlView,
    enabled: bool,
    dock: &Dock,
) -> El {
    use rizz_vm::forge::keybed::KeybedControlKind;
    let b = control.bounds;
    let octave = control.kind == KeybedControlKind::Octave;
    let name = if octave { "octave" } else { "velocity" };
    let button = |up: bool| {
        let (suffix, symbol, direction) = if up {
            ("up", "+", "Increase")
        } else {
            ("down", "-", "Decrease")
        };
        let key = format!("forge-keybed-{name}-{suffix}");
        let face = super::fx::button(t, key.clone(), symbol, 26., false, enabled, |_| {})
            .label(format!("{direction} {name}"))
            .press_on_return()
            .preserve_focus_on_press(true)
            .h(28.)
            .absolute(if up { b.width - 26. } else { 0. }, (b.height - 28.) / 2.);
        if !enabled {
            return face;
        }
        dock.button(face, key, move |s, _| {
            if !eligible(s) {
                return;
            }
            let Some(e) = &mut s.forge.editor else { return };
            let model = &mut e.keybed.model;
            match (octave, up) {
                (true, true) => model.octave_up(),
                (true, false) => model.octave_down(),
                (false, _) => model.step_velocity(if up { 8 } else { -8 }),
            };
        })
    };
    el().size(b.width, b.height)
        .absolute(b.x, b.y)
        .child(button(false))
        .child(
            text(control.label.clone())
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("forge-keybed-{name}-label"))
                .absolute(34., 3.),
        )
        .child(
            text(control.value_text.clone())
                .font(LABEL)
                .color(t.text)
                .key(format!("forge-keybed-{name}-value"))
                .label(control.accessibility_label.clone())
                .a11y_value(control.accessibility_value.clone())
                .absolute(34., 19.),
        )
        .child(button(true))
}

/// The keybed surface for the playable panel: contract controls, the
/// two-tier keyboard and the status line, all at shared-frame coordinates.
pub(super) fn view(
    s: &Studio,
    e: &super::editor::Editor,
    t: Tokens,
    width: f32,
    notes: Option<String>,
    dock: &Dock,
) -> El {
    let kb = &e.keybed;
    let open = kb.expanded(s.forge.playable);
    let height = required_height(width, open);
    let problem = unavailable(s, e);
    let enabled = problem.is_none();
    let target = e.draft.target().track;
    let destination = s
        .song
        .doc()
        .tracks()
        .iter()
        .enumerate()
        .find(|(_, track)| track.id() == target)
        .map_or_else(
            || "Track removed".to_owned(),
            |(i, track)| format!("Track {:02} · {}", i + 1, track.name()),
        );
    let strip = el()
        .key("forge-keybed")
        .size(width, height)
        .child(toggle(s, e, t, open, dock).absolute(0., 5.));
    let start = TOGGLE + 12.;
    let mut header = row()
        .size(width - start, HEADER)
        .absolute(start, 0.)
        .gap(12.)
        .center_y()
        .child(
            text(destination.clone())
                .key("forge-keybed-destination")
                .font(LABEL)
                .color(t.text)
                .min_w(0.)
                .truncate()
                .label(destination.clone())
                .help(destination),
        );
    if !open {
        header = header.child(
            text(problem.unwrap_or("Keyboard hidden"))
                .key("forge-keybed-status")
                .font(CAPTION)
                .color(t.secondary)
                .min_w(0.)
                .truncate(),
        );
        return strip.child(header);
    }
    let Ok(view) = keybed_view(kb.model(), width, height) else {
        return strip.child(header);
    };
    let pedal = &view.pedal_control;
    let midi = s.midiin.input.connected();
    let controls_width = pedal.bounds.x + pedal.bounds.width + if midi { 94. } else { 0. };
    let strip = strip.child(header.w(width - start - controls_width - 12.));
    let mut controls = el()
        .size(controls_width, HEADER)
        .absolute(width - controls_width, 0.)
        .child(stepper(t, &view.octave_control, enabled, dock))
        .child(stepper(t, &view.velocity_control, enabled, dock));

    let pedal_on = pedal.active;
    let sustain = super::fx::button(
            t,
            "forge-keybed-pedal",
            if pedal_on { "Sustain on" } else { "Sustain off" },
            pedal.bounds.width - 8.,
            pedal_on,
            enabled,
            |_| {},
        )
        .role("switch")
        .checked(pedal_on)
        .press_on_return()
        .h(pedal.bounds.height - 8.)
        .preserve_focus_on_press(true)
        .help("Sustain notes while editing. Try moving cutoff, wavetable position or oscillator level. Toggle again to release sustained notes.")
        .absolute(pedal.bounds.x + 4., pedal.bounds.y + 4.);
    controls = controls.child(if enabled {
        dock.button(sustain, "forge-keybed-pedal", |s, tx| {
            if !tx.key_repeat() && accepts_input(s, tx) && typing::begin(s, tx) {
                perform(s, |model| model.set_pedal(!model.pedal()));
                tx.instant();
            }
        })
    } else {
        sustain
    });
    if midi {
        let monitoring = midiin::monitoring(s);
        let monitor = super::fx::button(
            t,
            "forge-keybed-midi",
            if monitoring { "MIDI on" } else { "MIDI off" },
            86.,
            monitoring,
            enabled,
            |_| {},
        )
        .press_on_return()
        .preserve_focus_on_press(true)
        .help("Monitor the connected MIDI input through the selected track")
        .absolute(
            pedal.bounds.x + pedal.bounds.width + 8.,
            pedal.bounds.y + 4.,
        );
        controls = controls.child(if enabled {
            dock.button(monitor, "forge-keybed-midi", |s, _| {
                midiin::toggle_monitor(s)
            })
        } else {
            monitor
        });
    }

    // Keys: contract bounds inside the keyboard area; black keys overlay
    // whites exactly where the frame puts them. Press states come from the
    // contract view — the host never derives ownership.
    let mut surface = el()
        .key("forge-keybed-keys")
        .size(width, height)
        .child(controls);
    let palette = crate::Palette::new(s.style, width, height, 1.);
    for key in view.white_keys.iter().chain(&view.black_keys) {
        let letter = if enabled {
            typing_label(kb.model(), key.key)
        } else {
            None
        };
        surface = surface.child(key_cell(s, key, &palette, letter, enabled));
    }

    let (monitor, warning) = monitor_status(s, problem);
    let status = view.frame.status_bounds;
    let footer = row()
        .key("forge-keybed-status")
        .size(status.width, status.height)
        .absolute(status.x, status.y)
        .gap(12.);
    let playing = notes.is_some();
    let message = notes.unwrap_or_else(|| {
        if !enabled {
            "Keyboard unavailable"
        } else if e.dirty() && !s.forge.playable {
            "Keys follow Play controls · Audition the full draft for envelope and routing edits"
        } else if e.dirty() {
            "Track + Play controls · use Audition for the full draft"
        } else {
            "Hold a letter or press a key to play the track"
        }
        .into()
    });
    let footer = footer
        .child(
            text(message.clone())
                .key("forge-play-notes")
                .font(if playing { LABEL } else { CAPTION })
                .color(if playing { t.accent } else { t.secondary })
                .grow(1.)
                .min_w(0.)
                .truncate()
                .help_when_truncated(message),
        )
        .child(
            text(monitor)
                .font(CAPTION)
                .color(if warning { t.warning } else { t.secondary })
                .key("forge-keybed-live")
                .help(MONITOR_HELP),
        );
    strip.child(surface.child(footer))
}

fn key_cell(
    s: &Studio,
    key: &rizz_vm::forge::keybed::KeybedKeyView,
    p: &crate::Palette,
    letter: Option<&str>,
    enabled: bool,
) -> El {
    let b = key.bounds;
    let pitch = key.key;
    let (midi_held, midi_sustained) = if enabled {
        midiin::key_state(s, pitch)
    } else {
        (false, false)
    };
    let face = face::Face {
        black: key.black,
        // The VM's `held` includes pedal-deferred owners.
        held: key.active_held_count > 0 || midi_held,
        sustained: key.sustained || midi_sustained,
        note: &key.note_name,
        typing: letter,
    }
    .paint(
        p,
        &format!("forge-keybed-key-{pitch}"),
        b.width - 1.,
        b.height - 1.,
    )
    // A piano key is part of the current performance, not a new focus
    // domain. Blurring the dock here would cancel the other owners
    // before pointer_down can register its independent gate.
    .preserve_focus_on_press(true)
    .label(format!(
        "{}{}{}{}",
        key.accessibility_label,
        letter.map_or_else(String::new, |k| format!(" · type {k}")),
        if midi_held { " · MIDI held" } else { "" },
        if midi_sustained {
            " · MIDI sustained"
        } else {
            ""
        }
    ))
    .absolute(b.x, b.y);
    if !enabled {
        return face.disabled(true);
    }
    face.on_drag(move |s: &mut Studio, d, tx| {
        match d.phase {
            _ if d.cancelled() => key_cancel(s),
            Phase::Down => key_down(s, pitch, tx),
            Phase::Up => key_up(s),
            _ => {}
        }
        tx.instant();
    })
}

const PHYSICAL: [KeybedPhysicalKey; 17] = {
    use KeybedPhysicalKey::*;
    [A, W, S, E, D, F, T, G, Y, H, U, J, K, O, L, P, Semicolon]
};

fn physical_key(byte: u8) -> Option<KeybedPhysicalKey> {
    PHYSICAL
        .into_iter()
        .find(|k| k.label().as_bytes() == [byte.to_ascii_uppercase()])
}

fn typing_label(model: &Keybed, pitch: u8) -> Option<&'static str> {
    let base = model.physical_note(KeybedPhysicalKey::A).ok()?;
    PHYSICAL
        .into_iter()
        .find(|key| key.semitone_offset() == i16::from(pitch) - i16::from(base))
        .map(KeybedPhysicalKey::label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(state: &mut State, key: u8) -> Vec<Input> {
        let intents = state
            .model
            .pointer_down(POINTER, key, KeybedPointerButton::Primary)
            .expect("press valid");
        state.translate(&intents)
    }

    fn release(state: &mut State) -> Vec<Input> {
        let intents = state
            .model
            .pointer_up(POINTER, KeybedPointerButton::Primary);
        state.translate(&intents)
    }

    #[test]
    fn printed_letters_match_real_attacks_including_sharps_and_the_last_octave() {
        let mut model = Keybed::default();
        for (octave, base, letters) in [
            (-1, 0, "AWSEDFTGYHUJKOLP;"),
            (4, 60, "AWSEDFTGYHUJKOLP;"),
            (9, 120, "AWSEDFTG"),
        ] {
            model.select_octave(octave).unwrap();
            let view = keybed_view(&model, 992., 186.).unwrap();
            let mut cells = view
                .white_keys
                .iter()
                .chain(&view.black_keys)
                .collect::<Vec<_>>();
            cells.sort_by_key(|key| key.key);
            let labels: String = cells
                .iter()
                .filter_map(|key| typing_label(&model, key.key))
                .collect();
            assert_eq!(labels, letters);
            for (offset, byte) in letters.bytes().enumerate() {
                let key = physical_key(byte.to_ascii_lowercase()).unwrap();
                assert_eq!(model.physical_note(key).unwrap(), base + offset as u8);
                assert_eq!(typing_label(&model, base + offset as u8), Some(key.label()));
            }
        }
        assert_eq!(physical_key(b'X'), None);
    }

    #[test]
    fn hiding_forgets_all_replay_owners_and_preserves_performance_settings() {
        let mut state = State::default();
        assert!(state.expanded(true));
        assert!(!state.expanded(false));
        state.model.octave_up();
        state.model.step_velocity(-8);
        let _ = state.model.set_pedal(true);
        press(&mut state, 72);
        assert!(release(&mut state).is_empty());
        let intents = state.model.press_physical(KeybedPhysicalKey::W).unwrap();
        state.translate(&intents);
        assert_eq!(state.opens.len(), 2);
        state.toggle(true);
        assert!(!state.expanded(true));
        assert!(state.opens.is_empty());
        assert_eq!(state.model.held_count(), 0);
        assert!(!state.model.pedal());
        assert!(
            state
                .model
                .release_physical(KeybedPhysicalKey::W)
                .is_empty()
        );
        state.toggle(false);
        state.reset();
        assert!(state.expanded(false));
        assert!(!state.expanded(true));
        assert_eq!((state.model.octave(), state.model.velocity()), (5, 92));
    }

    #[test]
    fn pointer_opens_carry_the_host_pointer_band() {
        let mut state = State::default();
        let events = press(&mut state, 60);
        let [
            Input::NoteOn {
                sample,
                pitch,
                note_id,
                velocity,
                channel,
            },
        ] = events.as_slice()
        else {
            panic!("one opening event: {events:?}");
        };
        assert_eq!(*sample, 0, "live input is stamped at the next block edge");
        assert_eq!(*pitch, 60);
        assert_eq!(*channel, 0);
        assert!(
            (POINTER_NOTE_BASE..POINTER_NOTE_BASE + 0x8000).contains(note_id),
            "pointer notes live at 0x30000+: {note_id:#x}"
        );
        assert!(
            !(0x20000..0x20800).contains(note_id),
            "never collides with the MIDI input band 0x20000..0x207ff"
        );
        assert!(
            (velocity - 100. / 127.).abs() < 1e-6,
            "contract default velocity 100 normalized to the unit range"
        );
    }

    #[test]
    fn exact_release_pairs_pitch_and_id_with_the_opening() {
        let mut state = State::default();
        let opening = press(&mut state, 64);
        let [
            Input::NoteOn {
                note_id: opened,
                pitch,
                ..
            },
        ] = opening.as_slice()
        else {
            panic!("one opening");
        };
        let opened = *opened;
        let pitch = *pitch;
        let events = release(&mut state);
        let [
            Input::NoteOff {
                sample,
                pitch: off_pitch,
                note_id,
                ..
            },
        ] = events.as_slice()
        else {
            panic!("one release: {events:?}");
        };
        assert_eq!(*sample, 0);
        assert_eq!(*off_pitch, pitch);
        assert_eq!(*note_id, opened, "release pairs the opening id exactly");
        assert!(state.opens.is_empty(), "no bookkeeping leaks");
    }

    #[test]
    fn mixed_pointer_and_physical_releases_retire_only_their_own_owner() {
        let mut state = State::default();
        // Physical (typing) owner opens C4 first…
        let physical = state
            .model
            .press_physical(KeybedPhysicalKey::A)
            .expect("physical press valid");
        let physical_events = state.translate(&physical);
        let [
            Input::NoteOn {
                note_id: physical_id,
                pitch: physical_pitch,
                ..
            },
        ] = physical_events.as_slice()
        else {
            panic!("one physical opening");
        };
        let physical_id = *physical_id;
        let physical_pitch = *physical_pitch;
        assert!(
            (TYPING_NOTE_BASE..TYPING_NOTE_BASE + 0x8000).contains(&physical_id),
            "physical owners keep the typing band 0x10000+: {physical_id:#x}"
        );
        // …then the pointer opens the same pitch (A is C at octave 4, key 60).
        assert_eq!(physical_pitch, 60, "A at the default octave is C4");
        let pointer_events = press(&mut state, 60);
        let [
            Input::NoteOn {
                note_id: pointer_id,
                ..
            },
        ] = pointer_events.as_slice()
        else {
            panic!("one pointer opening");
        };
        let pointer_id = *pointer_id;
        assert_ne!(pointer_id, physical_id, "two owners never share an id");

        // Releasing the pointer must retire only the pointer's opening.
        let events = release(&mut state);
        let [Input::NoteOff { note_id, .. }] = events.as_slice() else {
            panic!("exactly one release: {events:?}");
        };
        assert_eq!(*note_id, pointer_id);
        assert_eq!(state.opens.len(), 1, "the physical hold survives");

        // Releasing the physical key retires its own opening exactly once.
        let intents = state.model.release_physical(KeybedPhysicalKey::A);
        let events = state.translate(&intents);
        let [Input::NoteOff { note_id, .. }] = events.as_slice() else {
            panic!("exactly one release: {events:?}");
        };
        assert_eq!(*note_id, physical_id);
        assert!(state.opens.is_empty());
    }

    #[test]
    fn pedal_defers_release_until_the_pedal_lifts_exactly_once() {
        let mut state = State::default();
        press(&mut state, 60);
        let pedal_down = state.model.set_pedal(true);
        assert!(
            state.translate(&pedal_down).is_empty(),
            "pedal itself is host-side deferral, never an engine event"
        );
        let events = release(&mut state);
        assert!(
            events.is_empty(),
            "sustained hold emits no release while the pedal is down: {events:?}"
        );
        assert_eq!(state.opens.len(), 1, "the opening is still correlated");
        let pedal_up = state.model.set_pedal(false);
        let events = state.translate(&pedal_up);
        let [Input::NoteOff { note_id, .. }] = events.as_slice() else {
            panic!("pedal lift retires the sustained hold exactly once: {events:?}");
        };
        assert!(*note_id >= POINTER_NOTE_BASE);
        assert!(state.opens.is_empty());
    }

    #[test]
    fn blur_retires_every_hold_exactly_once() {
        let mut state = State::default();
        press(&mut state, 60);
        let intents = state
            .model
            .press_physical(KeybedPhysicalKey::D)
            .expect("valid");
        state.translate(&intents);
        assert_eq!(state.opens.len(), 2);
        let blur = state.model.blur();
        let events = state.translate(&blur);
        let offs: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, Input::NoteOff { .. }))
            .collect();
        assert_eq!(offs.len(), 2, "both owners retire: {events:?}");
        assert!(
            events.iter().all(|e| !matches!(e, Input::NoteOn { .. })),
            "blur never opens"
        );
        // A second blur is a no-op — exactness is not duplicated.
        let second = state.model.blur();
        let again = state.translate(&second);
        assert!(again.is_empty(), "second blur emits nothing: {again:?}");
    }
}
