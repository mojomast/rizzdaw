//! Shared lanes and helpers for the cohesive section renderings (ADSR,
//! filter response, oscillator, LFO). The sections' copy, ordering and
//! geometry come from the pinned shared views; these helpers only keep the
//! host chrome — stepping, roving focus, ring binding — identical across
//! every lane type.
use super::super::Studio;
use super::controls::Cursor;
use super::dock::{Dock, Gesture};
use super::edit;
use rizz_vm::forge::Target;
use rizz_vm::forge::control::{DiscreteStepAccumulator, ScalarControl};
use rizzdaw_rune::design::{LABEL, NUMBER, Tokens};
use rune::{El, el, row, text};

/// Only the current draft and focused discrete lane own a partial detent.
pub(super) struct PendingWheel {
    target: Target,
    key: &'static str,
    revision: u64,
    steps: DiscreteStepAccumulator,
}

/// One canonical step of a discrete or boolean control through the shared
/// scalar conversion, so stepping feel matches every other host exactly.
pub(super) fn step_control(s: &mut Studio, target: Target, key: &'static str, delta: f64) {
    s.forge.controls.wheel = None;
    edit(s, target, move |draft| {
        let control = ScalarControl::bind(draft, key).ok_or("Missing Forge lane control")?;
        let gesture = control.step_gesture(delta, false);
        control.apply(draft, gesture)?;
        Ok(())
    });
}

/// A discrete choice lane: ‹ value › stepping with the patch/DSP choice
/// names verbatim, because hosts must not invent aliases or parameter IDs.
/// Participates in the roving-anchor keyboard model exactly like the rotary
/// lanes: Page Up/Down selects a control, arrows step, clicks anchor it.
pub(super) struct LaneText {
    pub label: String,
    pub value: String,
    pub help: String,
    pub value_text: String,
}

pub(super) fn choice_lane(
    target: Target,
    key: &'static str,
    text_out: LaneText,
    cursor: Option<Cursor>,
    t: Tokens,
    dock: &Dock,
) -> El {
    let elem_key = format!("forge-deep-{key}");
    // The chevrons are real hit zones: mouse musicians step backwards and
    // forwards directly, while a press anywhere else on the lane advances
    // one step — the same canonical gesture as the keyboard, so pointer and
    // ring edits are indistinguishable in the draft.
    let chevron_label = text_out.label.clone();
    let chevron = |glyph: &'static str, delta: f64, zone: &str| {
        el().key(format!("{elem_key}-{zone}"))
            .padding(4.)
            .label(match delta {
                d if d < 0. => format!("Step {} back", chevron_label),
                _ => format!("Step {} forward", chevron_label),
            })
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                // Same keyboard seating as the lane body: a chevron click is
                // a choice edit on this lane, so the anchor must follow.
                if let Some(cursor) = cursor {
                    cursor.move_by(s, tx, 0);
                    if cursor.active {
                        step_control(s, target, key, delta);
                    }
                }
                tx.instant();
            })
            .child(text(glyph).font(LABEL).color(t.accent))
    };
    let face = row()
        .center_y()
        .gap(4.)
        .key(elem_key.clone())
        .role("slider")
        .label(text_out.label)
        .a11y_value(text_out.value)
        .help(format!(
            "{} Page Up/Down selects a control. Arrows step the choice.",
            text_out.help
        ))
        .child(chevron("‹", -1., "back"))
        .child(
            text(text_out.value_text)
                .font(NUMBER)
                .color(t.text)
                .max_lines(1)
                .key(format!("{elem_key}-value")),
        )
        .child(chevron("›", 1., "forward"));
    finish_lane(face, elem_key, target, key, cursor, t, dock)
}

/// A boolean toggle lane: the same stepping chrome as a choice lane, with
/// the canonical on/off readout as its value.
pub(super) fn toggle_lane(
    target: Target,
    key: &'static str,
    text_out: LaneText,
    cursor: Option<Cursor>,
    t: Tokens,
    dock: &Dock,
) -> El {
    // Boolean descriptors step off→on→off through the same canonical gesture
    // as choices; only the chrome differs, and even that stays consistent.
    choice_lane(target, key, text_out, cursor, t, dock)
}

fn finish_lane(
    face: El,
    elem_key: String,
    target: Target,
    key: &'static str,
    cursor: Option<Cursor>,
    t: Tokens,
    dock: &Dock,
) -> El {
    let Some(cursor) = cursor else {
        return face.disabled(true);
    };
    let face = face
        .focus_ring(2., 1., t.text)
        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            // The press must seat the keyboard exactly like a wheel edit:
            // moving the roving anchor here makes the lane focusable on the
            // very next render, so arrows edit the lane just clicked rather
            // than falling on a stale neighbour or nowhere at all. Inert
            // lanes still seat — inspection focus is preserved — but the
            // choice itself never steps.
            cursor.move_by(s, tx, 0);
            if cursor.active {
                step_control(s, target, key, 1.);
            }
            tx.instant();
        })
        .on_wheel(move |s: &mut Studio, wheel, tx| {
            if !cursor.active {
                // Inert lanes hold no wheel mutation at all; the gesture
                // bubbles so it can scroll the page like anywhere else.
                return false;
            }
            if wheel.cancelled || wheel.momentum || wheel.mods.cmd || wheel.mods.alt {
                s.forge.controls.wheel = None;
                return true;
            }
            let ticks = -wheel
                .ticks
                .unwrap_or_else(|| wheel.unrouted_dy.unwrap_or(wheel.dy) / 40.);
            if !ticks.is_finite() || ticks == 0. {
                return false;
            }
            // Wheel input need not start with a pointer down. Keep subsequent
            // keyboard edits and the reflow anchor on the lane just edited.
            let previous = s.forge.controls.wheel.take();
            cursor.move_by(s, tx, 0);
            let mut pending = None;
            edit(s, target, |draft| {
                let control =
                    ScalarControl::bind(draft, key).ok_or("Missing Forge lane control")?;
                let mut steps = previous
                    .filter(|p| {
                        p.target == target && p.key == key && p.revision == draft.edit_revision()
                    })
                    .map(|p| p.steps)
                    .unwrap_or_default();
                let delta = steps.push(&control, f64::from(ticks))?;
                if delta != 0. {
                    control.apply(draft, control.step_gesture(delta, false))?;
                }
                if steps.pending() != 0. {
                    pending = Some(PendingWheel {
                        target,
                        key,
                        revision: draft.edit_revision(),
                        steps,
                    });
                }
                Ok(())
            });
            s.forge.controls.wheel = pending;
            true
        })
        .on_focus_lost(move |s: &mut Studio, _| {
            let wheel = &mut s.forge.controls.wheel;
            if wheel
                .as_ref()
                .is_some_and(|p| p.key == key && p.target == target)
            {
                *wheel = None;
            }
        })
        .on_step(move |s: &mut Studio, delta, _| {
            if cursor.active {
                step_control(s, target, key, delta as f64);
            }
        })
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            match ev.key {
                rune::Key::PageUp => cursor.move_by(s, tx, -1),
                rune::Key::PageDown => cursor.move_by(s, tx, 1),
                _ if !cursor.active => return false,
                rune::Key::Left | rune::Key::Down => step_control(s, target, key, -1.),
                rune::Key::Right | rune::Key::Up => step_control(s, target, key, 1.),
                _ => return false,
            }
            true
        })
        .focusable(cursor.selected);
    dock.on_select(&elem_key, move |s| {
        let state = &mut s.forge.controls;
        if state.group == cursor.section {
            state.anchor = cursor.index;
        }
    });
    dock.bind(face, elem_key, move |s, gesture, tx| match gesture {
        Gesture::Step(delta, _) if cursor.active => step_control(s, target, key, f64::from(delta)),
        Gesture::Page(delta) => cursor.move_by(s, tx, delta),
        _ => (),
    })
}
