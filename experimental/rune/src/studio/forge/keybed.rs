//! Pointer keybed on the shared monitor: the VM contract owns key geometry,
//! note ownership and hold lifetimes; this host owns pixels, voice routing
//! and the note-id namespaces. Keybed input is editor-local audition — it
//! must never dirty the draft, enter undo or publish a document edit.
//!
//! Host-owned note ids live at 0x30000+ for pointer owners and 0x10000+ for
//! physical (typing) owners, staying distinct from the MIDI input namespace
//! (0x20000..0x207ff) so mixed releases retire exactly the right voice.

use crate::{Page, midiin, typing};
use rizz_vm::forge::keybed::{Keybed, KeybedIntent, KeybedOwner, KeybedPointerButton, keybed_view};
use rizzdaw_rune::controller::monitor::Input;
use rizzdaw_rune::design::{CAPTION, LABEL, Tokens};
use rune::{Color, El, Key, KeyEvent, Phase, Tx, col, el, text};
use std::collections::BTreeMap;

use super::super::Studio;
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
    /// Token to its opening pitch and host note id: contract NoteOff intents
    /// correlate by token alone, while engine releases need both. Two owners
    /// holding one pitch keep independent tokens, so mixed releases retire
    /// exactly the opening they belong to.
    opens: BTreeMap<u64, (u8, i32)>,
}

impl State {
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

/// The deep editor and stale sessions retain their draft but cannot perform.
/// The selected track must be the same one this editor was opened for.
pub(crate) fn eligible(s: &Studio) -> bool {
    s.forge.playable
        && s.forge.picker.is_none()
        && (s.page == Page::Devices || s.forge_docked() || crate::float::Panel::Devices.floated(s))
        && s.forge.editor.as_ref().is_some_and(|e| {
            let target = e.draft.target();
            e.writable(s, target)
                && s.song.doc().tracks().get(s.track).is_some_and(|track| {
                    track.id() == target.track && super::model::live_midi(track)
                })
        })
}

/// The shared cancellation epoch retires the audio gates, including any
/// releases queued behind an install. Drop the corresponding UI owners too.
pub(crate) fn reset(s: &mut Studio) {
    if let Some(e) = &mut s.forge.editor {
        e.keybed.model.blur();
        e.keybed.opens.clear();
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
    if eligible(s) && typing::begin(s, tx) {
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
    if !eligible(s)
        || tx.text_focused()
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
    if !tx.key_repeat() && typing::begin(s, tx) {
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

/// Height the playable surface reserves for the keybed strip.
pub(super) fn required_height(width: f32) -> f32 {
    // Frame height is octave-independent: controls band, keyboard band and
    // status line share one vertical budget at every octave.
    rizz_vm::forge::keybed::keybed_required_height(
        (width - 28.).max(rizz_vm::forge::keybed::KEYBED_MINIMUM_WIDTH),
        4,
    )
    .unwrap_or(170.)
        + 8.
}

fn step_button(
    t: Tokens,
    key: &str,
    label: &str,
    x: f32,
    y: f32,
    act: impl Fn(&mut Studio) + 'static,
) -> El {
    super::super::fx::button(t, key, label, 22., false, true, act)
        .preserve_focus_on_press(true)
        .h(22.)
        .absolute(x, y)
}

/// The keybed surface for the playable panel: contract controls, the
/// two-tier keyboard and the status line, all at shared-frame coordinates.
pub(super) fn view(s: &Studio, e: &super::editor::Editor, t: Tokens, w: f32) -> El {
    let kb = &e.keybed;
    let width = (w - 28.).max(rizz_vm::forge::keybed::KEYBED_MINIMUM_WIDTH);
    let height = required_height(w) - 8.;
    let view = keybed_view(kb.model(), width, height).expect("width and height valid");
    let live = eligible(s) && typing::ready(s);

    let mut surface = el()
        .key("forge-keybed-keys")
        .size(width, view.frame.height.max(height));

    // Octave control: stepper buttons inside the contract bounds, value in
    // the middle. The control band is wide enough for the trio at both
    // compact and expanded sizes.
    let octave = &view.octave_control;
    let (ox, oy, ow) = (octave.bounds.x, octave.bounds.y, octave.bounds.width);
    let oh = octave.bounds.height;
    surface = surface
        .child(step_button(
            t,
            "forge-keybed-octave-down",
            "-",
            ox,
            oy + (oh - 22.) / 2.,
            |s| {
                if let Some(e) = &mut s.forge.editor {
                    e.keybed.model.octave_down();
                }
            },
        ))
        .child(
            text(octave.value_text.clone())
                .font(LABEL)
                .color(t.text)
                .key("forge-keybed-octave-value")
                .label(octave.accessibility_label.clone())
                .absolute(ox + 26., oy + (oh - 14.) / 2.),
        )
        .child(step_button(
            t,
            "forge-keybed-octave-up",
            "+",
            ox + ow - 22.,
            oy + (oh - 22.) / 2.,
            |s| {
                if let Some(e) = &mut s.forge.editor {
                    e.keybed.model.octave_up();
                }
            },
        ))
        .child(
            text("Octave")
                .font(CAPTION)
                .color(t.secondary)
                .key("forge-keybed-octave-label")
                .absolute(ox + 26., oy + oh - 12.),
        );

    let velocity = &view.velocity_control;
    let (vx, vy, vw) = (velocity.bounds.x, velocity.bounds.y, velocity.bounds.width);
    let vh = velocity.bounds.height;
    surface = surface
        .child(step_button(
            t,
            "forge-keybed-velocity-down",
            "-",
            vx,
            vy + (vh - 22.) / 2.,
            |s| {
                if let Some(e) = &mut s.forge.editor {
                    e.keybed.model.step_velocity(-8);
                }
            },
        ))
        .child(
            text(velocity.value_text.clone())
                .font(LABEL)
                .color(t.text)
                .key("forge-keybed-velocity-value")
                .label(velocity.accessibility_label.clone())
                .absolute(vx + 26., vy + (vh - 14.) / 2.),
        )
        .child(step_button(
            t,
            "forge-keybed-velocity-up",
            "+",
            vx + vw - 22.,
            vy + (vh - 22.) / 2.,
            |s| {
                if let Some(e) = &mut s.forge.editor {
                    e.keybed.model.step_velocity(8);
                }
            },
        ))
        .child(
            text("Velocity")
                .font(CAPTION)
                .color(t.secondary)
                .key("forge-keybed-velocity-label")
                .absolute(vx + 26., vy + vh - 12.),
        );

    let pedal = &view.pedal_control;
    let pedal_on = pedal.active;
    surface = surface.child(
        super::super::fx::button(
            t,
            "forge-keybed-pedal",
            "Pedal",
            pedal.bounds.width - 8.,
            pedal_on,
            eligible(s),
            |_| {},
        )
        .on_press(|s: &mut Studio, tx: &mut Tx| {
            if eligible(s) && typing::begin(s, tx) {
                perform(s, |model| model.set_pedal(!model.pedal()));
                tx.instant();
            }
        })
        .h(pedal.bounds.height - 8.)
        .preserve_focus_on_press(true)
        .help("Sustain notes while editing. Try moving cutoff, wavetable position or oscillator level. Toggle again to release sustained notes.")
        .absolute(pedal.bounds.x + 4., pedal.bounds.y + 4.),
    );
    if s.midiin.input.connected() {
        surface = surface.child(
            super::super::fx::button(
                t,
                "forge-keybed-midi",
                if s.midiin.monitor {
                    "MIDI on"
                } else {
                    "MIDI off"
                },
                86.,
                s.midiin.monitor,
                eligible(s),
                midiin::toggle_monitor,
            )
            .help("Monitor the connected MIDI input through the selected track")
            .absolute(
                pedal.bounds.x + pedal.bounds.width + 8.,
                pedal.bounds.y + 4.,
            ),
        );
    }

    // Keys: contract bounds inside the keyboard area; black keys overlay
    // whites exactly where the frame puts them. Press states come from the
    // contract view — the host never derives ownership.
    for key in &view.white_keys {
        surface = surface.child(key_cell(s, key, t, true));
    }
    for key in &view.black_keys {
        surface = surface.child(key_cell(s, key, t, false));
    }

    surface = surface
        .child(
            text(if view.held_count == 0 {
                view.status_text.clone()
            } else {
                format!(
                    "{} held · {} sustained · C{} · velocity {}",
                    view.active_held_count,
                    view.sustained_count,
                    kb.model.octave(),
                    kb.model.velocity()
                )
            })
            .font(CAPTION)
            .color(t.secondary)
            .max_lines(1)
            .key("forge-keybed-status")
            .label(format!(
                "Forge keybed · {} · A W S E D F T G Y H U J K O L P ;",
                view.status_text
            ))
            .absolute(view.frame.status_bounds.x, view.frame.status_bounds.y),
        )
        .child(
            text(if live {
                if s.null {
                    "silent driver"
                } else {
                    "live · track FX"
                }
            } else if eligible(s) && typing::warming(s) {
                "preparing…"
            } else {
                "monitor off"
            })
            .font(CAPTION)
            .color(if live { t.accent } else { t.secondary })
            .key("forge-keybed-live")
            .help("The keybed follows draft changes to filter cutoff, wavetable position, oscillator level and glide. Apply other changes to hear them here.")
            .absolute(
                view.frame.status_bounds.x + view.frame.status_bounds.width - 100.,
                view.frame.status_bounds.y,
            ),
        );

    col().key("forge-keybed").child(surface)
}

fn key_cell(s: &Studio, key: &rizz_vm::forge::keybed::KeybedKeyView, t: Tokens, white: bool) -> El {
    let b = key.bounds;
    let pitch = key.key;
    let (midi_held, midi_sustained) = midiin::key_state(s, pitch);
    let held = key.held || midi_held;
    let fill = if held {
        t.accent
    } else if key.sustained || midi_sustained {
        t.accent.mix(t.panel, 0.45)
    } else if white {
        Color::WHITE.mix(t.panel, 0.12)
    } else {
        Color::BLACK.mix(t.panel, 0.25)
    };
    let ink = if held || !white {
        Color::WHITE
    } else {
        Color::BLACK
    };
    el().key(format!("forge-keybed-key-{pitch}"))
        // A piano key is part of the current performance, not a new focus
        // domain. Blurring the dock here would cancel the other owners
        // before pointer_down can register its independent gate.
        .preserve_focus_on_press(true)
        .label(format!(
            "{}{}{}",
            key.accessibility_label,
            if midi_held { " · MIDI held" } else { "" },
            if midi_sustained {
                " · MIDI sustained"
            } else {
                ""
            }
        ))
        .size(b.width - 1., b.height - 1.)
        .fill(fill)
        .radius(3.)
        .border(1., if held { t.accent } else { t.secondary })
        .child(
            text(if white {
                key.note_name.clone()
            } else {
                String::new()
            })
            .font(CAPTION)
            .color(ink)
            .absolute(3., b.height - 16.),
        )
        .absolute(b.x, b.y)
        .on_drag(move |s: &mut Studio, d, tx| {
            match d.phase {
                _ if d.cancelled() => key_cancel(s),
                Phase::Down => key_down(s, pitch, tx),
                Phase::Up => key_up(s),
                _ => {}
            }
            tx.instant();
        })
}

fn physical_key(byte: u8) -> Option<rizz_vm::forge::keybed::KeybedPhysicalKey> {
    use rizz_vm::forge::keybed::KeybedPhysicalKey::*;
    [A, W, S, E, D, F, T, G, Y, H, U, J, K, O, L, P, Semicolon]
        .into_iter()
        .find(|k| k.label().as_bytes() == [byte.to_ascii_uppercase()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_vm::forge::keybed::KeybedPhysicalKey;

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
