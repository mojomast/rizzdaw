//! The playable Forge instrument surface: the musician-facing performance
//! panel for one bound instrument. It shares exactly one draft session with
//! the deep patch editor — opening either view binds the same document
//! target, and Audition, Cancel and Apply name the same operations in both.
//!
//! The seven continuous controls are the canonical control-id prefix shared
//! with the independent VST3 host bank: same keys, same normalized wire
//! positions, same gesture conversions through `ScalarControl`, so a
//! performance move means the identical patch change in either host.

use super::{
    Studio, controls,
    dock::{self, Dock, Gesture},
    editor, fx,
};
use rizz_vm::forge::control::{Gesture as ScalarGesture, ScalarControl, parse, position, readout};
use rizz_vm::forge::{Draft, Preset, Target};
use rizzdaw_rune::design::{CAPTION, SECTION, TITLE, Tokens};
use rune::{El, Phase, TextStyle, col, row, spacer, text};

#[path = "playable/surface.rs"]
mod surface;

const BODY: TextStyle = TextStyle::new(14., 550.).lh(18.);
const VALUE: TextStyle = TextStyle::new(14., 550.).mono().lh(18.);

/// The canonical continuous scalar prefix, in `forge_node::control_id` order.
/// These are the seven host-backed parameters of the independent VST3
/// edition; the playable surface exposes exactly the same set.
pub(crate) const SCALARS: [&str; 7] = [
    "filter1.cutoff",
    "filter2.cutoff",
    "osc1.pos",
    "osc2.pos",
    "osc1.level",
    "osc2.level",
    "glide.time",
];

fn name(key: &'static str) -> &'static str {
    match key {
        "filter1.cutoff" => "Cutoff A",
        "filter2.cutoff" => "Cutoff B",
        "osc1.pos" => "Wave A",
        "osc2.pos" => "Wave B",
        "osc1.level" => "Level A",
        "osc2.level" => "Level B",
        "glide.time" => "Glide time",
        _ => key,
    }
}

fn descriptor(key: &str) -> &'static rizz_dsp::forge::params::Descriptor {
    rizz_dsp::forge::params::DESCRIPTORS
        .iter()
        .find(|d| d.key == key)
        .unwrap_or(&rizz_dsp::forge::params::DESCRIPTORS[0])
}

/// Open the shared session on this target and present it as the playable
/// surface. Binding, validation and the writability gate all belong to the
/// deep editor's session machinery; this is only a view choice.
pub(super) fn open(s: &mut Studio, target: Target) {
    editor::open(s, target, None);
    if s.forge.editor.is_some() {
        s.forge.playable = true;
    }
}

/// Start or reap just the two source banks. Returns true while work remains.
/// Normal windows use Forge poll after mount. A headless view with polling
/// disabled can call this before capture without servicing audio or devices.
pub(crate) fn prepare_sources(s: &mut Studio) -> bool {
    if !s.forge.playable {
        return false;
    }
    let Some(e) = &mut s.forge.editor else {
        return false;
    };
    super::viz::maintain_sources(&mut e.viz, &e.draft);
    e.viz.waiting()
}

fn step_scalar(draft: &mut Draft, key: &'static str, delta: f64, fine: bool) -> Result<(), String> {
    let control = ScalarControl::bind(draft, key).ok_or("Missing Forge control")?;
    let gesture = control.step_gesture(delta, fine);
    control.apply(draft, gesture)?;
    Ok(())
}

fn apply_scalar(
    draft: &mut Draft,
    key: &'static str,
    gesture: ScalarGesture,
) -> Result<(), String> {
    ScalarControl::bind(draft, key)
        .ok_or("Missing Forge control")?
        .apply(draft, gesture)?;
    Ok(())
}

/// Step the factory library in performance order. Stepping is an ordinary
/// draft edit: it can be auditioned before Apply, and Cancel still restores
/// the document state exactly.
fn step_preset(s: &mut Studio, target: Target, delta: isize) {
    let all = rizz_dsp::forge::presets::ALL;
    if all.is_empty() {
        return;
    }
    let Some(e) = &s.forge.editor else { return };
    if e.draft.target() != target {
        return;
    }
    let current = all.iter().position(|p| p.name == e.draft.name());
    let next = match current {
        Some(i) => (i as isize + delta).rem_euclid(all.len() as isize) as usize,
        // From a custom patch the first step lands on the nearest end of the
        // library rather than jumping into the middle.
        None if delta < 0 => all.len() - 1,
        None => 0,
    };
    let Some(factory) = all.get(next) else { return };
    editor::edit(s, target, move |d| {
        d.select(&Preset::from_factory(factory)?)
    });
    if s.notice.is_empty() {
        s.notice = format!("Forge preset {}", factory.name);
        s.pending = 6;
    }
}

#[allow(clippy::too_many_lines)]
fn knob(
    s: &Studio,
    e: &editor::Editor,
    t: Tokens,
    key: &'static str,
    size: f32,
    dock: &Dock,
) -> El {
    let target = e.draft.target();
    let d = descriptor(key);
    let value = e.draft.value(key).unwrap_or_default();
    let x = position(d, &value).unwrap_or_default();
    let label = readout(d, &value);
    let ready = e.writable(s, target);
    let colors = fx::PedalColors {
        enclosure: t.raised,
        edge: t.stroke,
        accent: t.accent,
        ink: t.text,
        metal: t.secondary,
    };
    let modulated = e
        .draft
        .routes()
        .iter()
        .any(|r| r["dest"].as_str() == Some(key));
    let face = fx::knob_face(
        size, x as f32, colors, ready, d.min < 0. && d.min == -d.max,
        s.forge.controls.transaction.as_ref().is_some_and(|tr| tr.key() == key),
        controls::travel(&e.draft, key),
    )
        .key(format!("forge-play-{key}"))
        .role("slider")
        .label(name(key))
        .range_value(x, 0., 1.)
        .a11y_value(label.clone())
        .help(format!(
            "{} Drag up/right to increase. Up/Down or wheel adjust; Shift for fine changes. Enter or click the value to type. Delete or double-click resets.{}",
            d.help,
            if modulated { " Outer arc: configured draft modulation range." } else { "" }
        ));
    if !ready {
        return face.disabled(true);
    }
    let apply_one = move |s: &mut Studio, gesture: ScalarGesture| {
        super::edit(s, target, move |draft| apply_scalar(draft, key, gesture));
    };
    let step_one = move |s: &mut Studio, delta: f64, fine: bool| {
        super::edit(s, target, move |draft| step_scalar(draft, key, delta, fine));
    };
    let face = face
        .cursor(rune::Cursor::Grab)
        .focus_ring(2., 1., t.text)
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            match ev.key {
                rune::Key::Delete => apply_one(s, ScalarGesture::Reset),
                rune::Key::Up | rune::Key::Right if ev.mods.shift => step_one(s, 1., true),
                rune::Key::Down | rune::Key::Left if ev.mods.shift => step_one(s, -1., true),
                rune::Key::Enter => controls::begin_entry(s, tx, key, ""),
                rune::Key::Text(ref typed)
                    if typed.chars().count() == 1 && !typed.contains(char::is_control) =>
                {
                    controls::begin_entry(s, tx, key, typed);
                }
                _ => return false,
            }
            true
        })
        .on_step(move |s: &mut Studio, delta, _| step_one(s, delta as f64, false))
        .on_step_limit(move |s: &mut Studio, end, _| {
            apply_one(s, ScalarGesture::SetPosition(if end { 1. } else { 0. }))
        })
        .on_set_value(move |s: &mut Studio, v, _| {
            if v.is_finite() {
                apply_one(s, ScalarGesture::SetPosition(v));
            }
        })
        .on_double_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            if controls::accept_press(s, target, key, tx) {
                apply_one(s, ScalarGesture::Reset);
            }
        })
        .on_wheel(move |s: &mut Studio, wheel, tx| {
            if wheel.touch
                || wheel.cancelled
                || wheel.momentum
                || !dock::wheel_target(s, tx, &format!("forge-play-{key}"), wheel.precise)
            {
                return false;
            }
            let Some(ticks) = crate::precision::wheel_ticks(
                wheel.mods,
                wheel.dx,
                wheel.unrouted_dy.unwrap_or(wheel.dy),
                wheel.ticks,
            ) else {
                return false;
            };
            dock::focus(s, tx, format!("forge-play-{key}"));
            step_one(s, f64::from(ticks), wheel.mods.shift);
            tx.instant();
            true
        })
        .on_drag(move |s: &mut Studio, drag, tx| {
            if drag.phase == Phase::Down {
                dock::focus(s, tx, format!("forge-play-{key}"));
            }
            controls::drag_scalar(s, target, key, drag, tx);
        })
        .focusable(true);
    dock.bind(
        face,
        format!("forge-play-{key}"),
        move |s, gesture, tx| match gesture {
            Gesture::Press => controls::begin_entry(s, tx, key, ""),
            Gesture::Step(delta, fine) => step_one(s, f64::from(delta), fine),
            Gesture::Reset => apply_one(s, ScalarGesture::Reset),
            _ => {}
        },
    )
}

fn knob_column(
    s: &Studio,
    e: &editor::Editor,
    t: Tokens,
    key: &'static str,
    size: f32,
    width: f32,
    dock: &Dock,
) -> El {
    let d = descriptor(key);
    let target = e.draft.target();
    let value = e.draft.value(key).unwrap_or_default();
    let label = readout(d, &value);
    // Exact entry replaces the readout while open, mirroring the deep editor:
    // one shared entry slot, keyed by descriptor, committed through the same
    // canonical parse. Enter commits, Escape cancels, a rejected parse keeps
    // the typed text open for correction.
    let entry = s.forge.controls.entry_for(key);
    let readout_slot = if let Some(edit) = entry {
        rune::text_input(edit, VALUE)
            .key(format!("forge-entry-{key}"))
            .on_mount(move |_: &mut Studio, tx| {
                tx.focus(format!("forge-entry-{key}"), false);
            })
            .label(format!("Exact value for {}", name(key)))
            .help("Type a value with units, Enter commits, Escape cancels.")
            .single_line()
            .size((width - 8.).min(132.), 24.)
            .padding(2.)
            .color(t.text)
            .fill(t.background)
            .radius(4.)
            .focus_ring(1., 1., t.accent)
            .on_edit_opt(move |s: &mut Studio| {
                s.forge
                    .controls
                    .entry
                    .as_mut()
                    .filter(|(open, _)| *open == key)
                    .map(|(_, edit)| edit)
            })
            .on_focus_change(move |s: &mut Studio, focused, tx| {
                if !focused && s.forge.controls.entry_for(key).is_some() {
                    s.forge.controls.entry = None;
                    tx.instant();
                }
            })
            .on_key_preview(move |s: &mut Studio, ev, tx| {
                if ev.key == rune::Key::Escape && s.forge.controls.entry_for(key).is_some() {
                    s.forge.controls.entry = None;
                    dock::focus(s, tx, format!("forge-play-{key}"));
                    true
                } else {
                    false
                }
            })
            .on_submit(move |s: &mut Studio, tx| {
                let Some(edit) = s.forge.controls.entry_for(key) else {
                    return;
                };
                let typed = edit.text.clone();
                super::edit(s, target, move |draft| {
                    let value = parse(d, &typed)?;
                    draft.set(d.key, value)
                });
                if s.notice.is_empty() {
                    s.forge.controls.entry = None;
                    dock::focus(s, tx, format!("forge-play-{}", d.key));
                } else {
                    // Keep the original caret and edit history for retry.
                    tx.focus(format!("forge-entry-{key}"), false);
                    tx.instant();
                }
            })
    } else {
        let readout = text(label)
            .font(VALUE)
            .px(6.)
            .fill(t.background)
            .radius(t.control_radius)
            .color(if e.writable(s, target) {
                t.accent
            } else {
                t.secondary
            })
            .max_lines(1)
            .key(format!("forge-play-readout-{key}"));
        if e.writable(s, target) {
            readout
                .help("Click to type a value. Enter commits; Escape cancels.")
                .on_drag(move |s: &mut Studio, drag, _| controls::press_phase(s, target, key, drag))
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                    if !controls::accept_press(s, target, key, tx) {
                        return;
                    }
                    dock::focus(s, tx, format!("forge-play-{key}"));
                    controls::begin_entry(s, tx, key, "");
                })
                .focusable(false)
        } else {
            readout
        }
    };
    col()
        .w(width)
        .items_center()
        .gap(4.)
        .child(text(name(key)).font(BODY).color(t.text).max_lines(1))
        .child(knob(s, e, t, key, size, dock))
        // Keep the pointer target still when the exact editor replaces a value.
        .child(row().h(24.).center_y().child(readout_slot))
}

pub(super) fn view(s: &Studio, e: &editor::Editor, t: Tokens, w: f32, h: f32, dock: &Dock) -> El {
    if !s.forge.playable {
        return surface::editing(s, e, t, w, h, dock);
    }
    let target = e.draft.target();
    let ready = e.writable(s, target);
    let current = e.current(s);
    let layout = surface::Layout::new(w, h, s.forge.picker.is_some(), e.keybed.expanded(true));

    let identity = e.title(s);
    use rizz_vm::forge::FactoryModification;
    let relation = e.draft.factory_modification();

    let status = if e.submitted {
        "Rendering verified print…".into()
    } else if !current {
        "Source changed · cancel and reopen".into()
    } else if e.draft.dirty() {
        "Draft · Apply to track".into()
    } else {
        "Applied".into()
    };
    let silent = e.audition.enabled() && e.audition.status().is_some();
    let status = if silent {
        format!("{status} · audition silent")
    } else {
        status
    };

    let mut header = row()
        .key("forge-play-identity")
        .center_y()
        .gap(8.)
        .min_w(0.)
        .grow(1.)
        .child(
            text(e.draft.name().to_owned())
                .font(if w >= 960. { TITLE } else { SECTION })
                .color(t.text)
                .min_w(0.)
                .truncate()
                .label(identity.clone())
                .help(identity)
                .key("forge-play-title"),
        );
    if relation == FactoryModification::Modified {
        header = header.child(
            text("Modified")
                .font(CAPTION)
                .color(t.warning)
                .key("forge-play-modified")
                .label("Modified from the factory preset"),
        );
    } else {
        let origin = if relation == FactoryModification::Unmodified {
            "Factory"
        } else if e.draft.patch().get("preset").is_some() {
            "Embedded"
        } else {
            "Custom"
        };
        header = header.child(
            text(origin)
                .font(CAPTION)
                .color(t.secondary)
                .truncate()
                .key("forge-play-origin")
                .label(origin),
        );
    }
    // Give source and audition problems the whole available status area.
    if current
        && !e.submitted
        && !silent
        && s.forge.picker.is_none()
        && let Some(summary) = layout.source_summary(&e.draft, t)
    {
        header = header.child(summary);
    }
    let status = text(status.clone())
        .font(BODY)
        .color(if !current || silent {
            t.warning
        } else {
            t.accent
        })
        .min_w(0.)
        .truncate()
        .help_when_truncated(status);
    header = header.child(spacer()).child(if current {
        status.key("forge-play-status")
    } else {
        status
            .key("forge-play-stale")
            .label("The arrangement changed since this session opened · cancel and reopen")
    });

    // Preset stepping is a draft edit through the same validation path as
    // every other control; the browser's dirty-guard does not apply here
    // because Cancel always restores the document state.
    let stepper = row()
        .center_y()
        .gap(4.)
        .child({
            let face = fx::button(t, "forge-play-preset-prev", "<", 32., false, ready, |_| {})
                .press_on_return()
                .label("Previous factory preset")
                .help("Previous factory preset (draft edit; Cancel restores)")
                .h(32.);
            if ready {
                dock.button(face, "forge-play-preset-prev", move |s, _tx| {
                    step_preset(s, target, -1)
                })
            } else {
                face
            }
        })
        .child({
            let face = fx::button(t, "forge-play-preset-next", ">", 32., false, ready, |_| {})
                .press_on_return()
                .label("Next factory preset")
                .help("Next factory preset (draft edit; Cancel restores)")
                .h(32.);
            if ready {
                dock.button(face, "forge-play-preset-next", move |s, _tx| {
                    step_preset(s, target, 1)
                })
            } else {
                face
            }
        });

    let audition_button = fx::button(
        t,
        "forge-audition",
        "Audition",
        84.,
        e.audition.enabled(),
        !e.submitted && current,
        |_| {},
    )
    .help(if let Some(problem) = e.audition.status() {
        format!("Audition silent: {problem}")
    } else {
        "Hear the draft looped through its own score after each edit.".to_owned()
    });
    // Ring activation bypasses the disabled face, so a stale session drops
    // the binding itself: there is no input path that can restart preview
    // playback of a draft the arrangement no longer contains.
    let audition_button = if e.submitted || !current {
        audition_button
    } else {
        dock.button(audition_button, "forge-audition", move |s, _tx| {
            if let Some(e) = &mut s.forge.editor {
                let on = !e.audition.enabled();
                e.audition.set_enabled(on);
            }
        })
    };
    let cancel_button = fx::button(
        t,
        "forge-cancel",
        "Cancel",
        72.,
        false,
        !e.submitted,
        |_| {},
    );
    let cancel_button = if e.submitted {
        cancel_button
    } else {
        dock.button(cancel_button, "forge-cancel", move |s, tx| {
            editor::cancel(s, target);
            if s.forge.editor.is_none() {
                s.forge.playable = false;
                tx.focus(editor::pedal_key(s, "forge-play"), true);
            }
        })
    };
    let can_apply = ready && e.draft.dirty();
    let apply_button = fx::button(t, "forge-apply", "Apply", 72., can_apply, can_apply, |_| {});
    let apply_button = if can_apply {
        dock.button(apply_button, "forge-apply", move |s, tx| {
            editor::apply(s, target);
            dock::focus(s, tx, editor::retry_key(s));
        })
    } else {
        apply_button
    };
    let deep_button = fx::button(t, "forge-play-deep", "Deep edit", 92., false, true, |_| {})
        .press_on_return()
        .help("Open the full patch editor on this same draft")
        .h(32.);
    let deep_button = dock.button(deep_button, "forge-play-deep", move |s, tx| {
        if s.forge.editor.is_some() {
            super::keybed::switch_mode(s, false);
            dock::focus(s, tx, "forge-tab-Sound");
        }
    });

    let initial = if dock.enabled() {
        dock::ROOT.into()
    } else {
        format!("forge-play-{}", SCALARS[0])
    };
    let browse_button = fx::button(t, "forge-play-browse", "Browse", 76., false, ready, |_| {})
        .press_on_return()
        .help("Search and preview factory presets; arrows preview, Enter or a row press chooses, Escape closes")
        .h(32.);
    let browse_button = if ready {
        dock.button(browse_button, "forge-play-browse", move |s, tx| {
            if s.forge.editor.is_some() && s.forge.picker.is_none() {
                crate::typing::cancel(s);
                s.forge.picker = Some(super::picker::Picker::open());
                tx.instant();
            }
        })
    } else {
        browse_button
    };
    let bar = row()
        .center_y()
        .gap(8.)
        .size(layout.inner(), layout.bar)
        .key("forge-play-bar")
        .on_mount(move |_: &mut Studio, tx| tx.focus(initial.clone(), true))
        .child(stepper)
        .child(browse_button)
        .child(header)
        .child(audition_button.h(32.))
        .child(cancel_button.h(32.))
        .child(apply_button.h(32.))
        .child(deep_button);

    let (width, height) = (layout.width, layout.height);
    // Preserve the dock's scalar bindings while the picker occupies their slot.
    let knobs = layout.controls(s, e, t, dock);
    let body = if s.forge.picker.is_some() {
        super::picker::view(s, target, t, layout.inner(), layout.body)
    } else {
        layout.instrument(e, t, knobs)
    };
    let panel = col()
        .key(if dock.enabled() {
            "forge-play-panel"
        } else {
            dock::ROOT
        })
        .size(width, height)
        .min_w(width)
        .min_h(height)
        .padding(layout.pad)
        .gap(layout.gap)
        .fill(t.panel)
        .radius(t.panel_radius)
        .child(bar)
        .child(body)
        .child(layout.keyboard(s, e, t, dock));
    let inner = if width > w {
        row().size(w, height).min_h(height).scroll_x().child(panel)
    } else {
        panel
    };
    // Keep the bar (and its initial-focus mount) under the same parent when
    // collapsing the keyboard takes a short dock below the scroll threshold.
    col()
        .key("forge-play-viewport")
        .size(w, h)
        .scroll(rune::ScrollSpec::default())
        .child(inner)
}
