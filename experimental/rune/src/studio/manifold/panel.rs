//! The `manifold/plucked-string` editor panel: seven descriptor controls
//! with exact numeric entry, presets with favorites, Apply/Cancel/Undo/Redo
//! discipline, dirty-switch protection, stale-draft refusal, inert states
//! and feedback bound only to host-supplied readings. Everything interactive
//! funnels through [`crate::manifold::dispatch`]; the view itself is pure
//! presentation of module state.

use rune::tok::space::{S1, S2, S3, S6};
use rune::{Color, Cx, El, Key, Phase, ScrollSpec, Shape, canvas, col, el, row, spacer, text, text_input};
use rizzdaw_rune::design::{CAPTION, LABEL, NUMBER, SECTION, Tokens};

use super::descriptor::{self, ControlDescriptor, RowKind};
use super::state::{Action, DeviceFamily, GrainPositions, Health, PeakTruth, State, Waveform, clip_stale, control_supported, editor_region_effective, params_for};
use super::{Host, dispatch};

/// Panel entry point. `compact` selects the narrow layout (one column,
/// condensed preset rows); the caller derives it from window width so the
/// same contract serves 1920×1080 and compact arrangements.
pub fn view<S: Host + 'static>(s: &S, cx: &mut Cx<S>, t: Tokens, compact: bool) -> El {
    let _ = cx;
    let state = s.manifold();
    // U08 viewport rule: the panel is a vertical scroll viewport over its
    // whole content. The host wrapper may bind it to any height; nothing
    // inside the module clips interactively — overflow scrolls, and
    // keyboard focus reveals clipped controls through the viewport's native
    // focus scroll-into-view.
    let mut root = col()
        .key("manifold-panel")
        .gap(S3)
        .padding(S6)
        .scroll(ScrollSpec::default());
    root = root.child(header::<S>(s, state, t));
    if let Some(notice) = &state.notice {
        root = root.child(
            text(notice.clone())
                .font(CAPTION)
                .color(t.danger)
                .key("manifold-notice"),
        );
    }
    if state.pending_instance_switch.is_some() {
        root = root.child(instance_switch_guard::<S>(state, t));
    }
    match state.editor.as_ref() {
        Some(editor) => {
            let instance = state.instances.iter().find(|i| i.id == editor.instance);
            match instance {
                Some(instance) => {
                    if instance.health.ready() {
                        if editor.stale {
                            root = root.child(stale_banner::<S>(t));
                        }
                        if editor.pending_switch.is_some() {
                            root = root.child(switch_guard::<S>(state, t));
                        }
                        let controls = controls_section::<S>(state, t, compact);
                        let side = side_section::<S>(state, t, compact);
                        if compact {
                            root = root.child(controls).child(side);
                        } else {
                            root = root.child(
                                row()
                                    .gap(S6)
                                    .child(controls.grow(1.0))
                                    .child(side.w(300.0)),
                            );
                        }
                        root = root.child(commit_row::<S>(state, t));
                        if editor.beginner_guide {
                            root = root.child(beginner_guide::<S>(t));
                        }
                        if let Some(warning) = editor.media_truth.as_ref().and_then(|mt| mt.warning()) {
                            root = root.child(media_warning(t, &warning));
                        }
                        root = root.child(waveform_section::<S>(s, state, t));
                        root = root.child(inserts_section::<S>(state, t));
                        root = root.child(rhythm_section::<S>(state, t));
                        root = root.child(feedback_strip(state, t));
                    } else {
                        root = root.child(inert_panel::<S>(state, t, instance.health.clone()));
                    }
                }
                None => {
                    root = root.child(
                        text("The edited instance no longer exists.")
                            .font(LABEL)
                            .color(t.secondary),
                    );
                }
            }
        }
        None => {
            root = root.child(empty_state(t));
        }
    }
    root
}

fn header<S: Host + 'static>(s: &S, state: &State, t: Tokens) -> El {
    let dirty = state
        .editor
        .as_ref()
        .and_then(|e| state.instance(e.instance).map(|i| e.dirty(i)))
        .unwrap_or(false);
    let fixture = s.development_fixture();
    let instance_name = state
        .editor
        .as_ref()
        .and_then(|e| state.instance(e.instance))
        .map(|i| i.name.clone())
        .unwrap_or_else(|| "Instrument".to_owned());
    let mut head = row()
        .center_y()
        .gap(S2)
        .child(text(instance_name).font(SECTION).color(t.text));
    if fixture {
        head = head.child(
            text("DEVELOPMENT FIXTURE")
                .font(CAPTION)
                .color(t.background)
                .px(S2).py(S1)
                .fill(t.warning)
                .radius(4.0)
                .key("manifold-fixture-badge"),
        );
    }
    head.child(spacer()).child(if dirty {
        text("Edited — not applied").font(CAPTION).color(t.warning)
    } else {
        text("No unsaved changes").font(CAPTION).color(t.secondary)
    })
}

fn empty_state(t: Tokens) -> El {
    col().gap(S2).py(S6).center().child(
        text("No instrument open. Add one from the instrument menu.")
            .font(LABEL)
            .color(t.secondary),
    )
}

/// Missing/incompatible instruments stay visible but inert: the musician
/// keeps their saved state (original bytes preserved) and can see exactly
/// why nothing is editable.
fn inert_panel<S: Host + 'static>(state: &State, t: Tokens, health: Health) -> El {
    let (title, detail) = match &health {
        Health::Missing => (
            "Instrument unavailable".to_owned(),
            "The instrument dependency is missing. The saved state is preserved byte-exact, and the MIDI on the track stays editable. Reinstall or rescan the instrument to recover — or save a copy of the state first.".to_owned(),
        ),
        Health::Incompatible { reason } => (
            "Incompatible instrument state".to_owned(),
            format!("{reason} The original bytes are preserved untouched. You can keep editing MIDI, or save a copy of the state before upgrading."),
        ),
        Health::Ready => unreachable!("inert panel never renders for a ready instance"),
    };
    let editor = state.editor.as_ref();
    let mut list = col()
        .key("manifold-inert")
        .role("group")
        .label("Instrument unavailable — controls inert")
        .gap(S3)
        .padding(S6)
        .fill(t.panel)
        .border(1.0, t.stroke)
        .radius(8.0)
        .child(text(title).font(SECTION).color(t.warning))
        .child(text(detail).font(CAPTION).color(t.secondary).wrap())
        .child(
            row()
                .gap(S2)
                .child(
                    button::<S>(t, "Edit MIDI notes", true)
                        .on_press(|s: &mut S| dispatch(s, Action::RequestMidiNavigation)),
                )
                .child(
                    button::<S>(t, "Save a copy", true)
                        .on_press(|s: &mut S| dispatch(s, Action::RequestStateCopy)),
                ),
        );
    if let Some(editor) = editor {
        // The controls stay visible but disabled, so the state is inspectable
        // without any mutation path.
        let params = params_for(editor.family);
        for (slot, value) in editor.draft.iter().enumerate() {
            if let Some(p) = params.get(slot) {
                list = list.child(control_row_static(t, p, slot, *value, true));
            }
        }
    }
    list
}

fn stale_banner<S: Host + 'static>(t: Tokens) -> El {
    row()
        .key("manifold-stale")
        .center_y()
        .gap(S3)
        .padding(S3)
        .fill(t.panel)
        .border(1.0, t.warning)
        .radius(6.0)
        .child(
            text("This instrument changed outside the editor. Your draft is paused.")
                .font(CAPTION)
                .color(t.warning)
                .wrap(),
        )
        .child(spacer())
        .child(
            button::<S>(t, "Reload current", true)
                .help("Discard the paused draft and reload the instrument's current state")
                .on_press(|s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::ReloadStale);
                    // U64: the banner unmounts with the reload — focus must
                    // land on an operable control, never strand on the
                    // unmounted button. Same target chain as post-repair.
                    focus_after_repair::<S>(s, tx);
                }),
        )
        .child(
            button::<S>(t, "Close editor", true)
                .on_press(|s: &mut S| dispatch(s, Action::CloseEditor)),
        )
}

fn switch_guard<S: Host + 'static>(state: &State, t: Tokens) -> El {
    let name = state
        .editor
        .as_ref()
        .and_then(|e| e.pending_switch)
        .and_then(|i| state.presets.get(i))
        .map(|p| p.name.clone())
        .unwrap_or_default();
    row()
        .key("manifold-switch-guard")
        .role("alertdialog")
        .label("Discard unsaved changes?")
        .center_y()
        .gap(S3)
        .padding(S3)
        .fill(t.panel)
        .border(1.0, t.warning)
        .radius(6.0)
        .child(
            text(format!(
                "Loading \"{name}\" discards your unsaved edits."
            ))
            .font(CAPTION)
            .color(t.text)
            .wrap(),
        )
        .child(spacer())
        .child(
            button::<S>(t, "Discard edits", true)
                .on_press(|s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::ConfirmSwitch);
                    // U69: the guard unmounts — focus returns to the preset
                    // search, the context the guard was initiated from
                    // (production parity at 9d3b1fdd8). Never accidentally
                    // on Apply: one stray Enter would commit the draft.
                    tx.focus("manifold-preset-search", true);
                }),
        )
        .child(
            button::<S>(t, "Keep editing", true)
                .on_press(|s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::DeclineSwitch);
                    tx.focus("manifold-preset-search", true);
                }),
        )
}

fn controls_section<S: Host + 'static>(state: &State, t: Tokens, compact: bool) -> El {
    let editor = state.editor.as_ref().expect("controls need a session");
    // The reusable descriptor contract: presentation derives from the runtime
    // descriptor set, never from panel position. The plucked-string fixture's
    // certified set is fully known; should a host ever supply one that is
    // not, rows degrade exactly per the lab fallback rules instead of
    // fabricating mutation paths.
    let set = match editor.family {
        DeviceFamily::Strings => descriptor::plucked_string_set(),
        DeviceFamily::Granular => descriptor::granular_set(),
        DeviceFamily::Forge => Vec::new(),
    };
    let params = params_for(editor.family);
    let set_valid = descriptor::validate_set(&set).is_ok();
    let surface_name = match editor.family {
        DeviceFamily::Strings => "Plucked String controls",
        DeviceFamily::Granular => "Granular controls",
        DeviceFamily::Forge => "Instrument controls",
    };
    let any_supported = params.iter().any(|p| control_supported(editor, p.key));
    let mut list = col()
        .key("manifold-controls")
        .role("group")
        // U54: when every control is unsupported there is no cursor row for
        // focus to land on — the labeled group itself becomes the stable
        // fallback stop, present exactly in that state and never adding a
        // tab stop to the normal contract.
        .focusable(!any_supported)
        .label(surface_name)
        .gap(if compact { S1 } else { S2 })
        .focus_group();
    if !editor.modulation.is_empty() && !editor.modulation_connected {
        // Disconnected: frozen readings must not pass as live. Show the
        // state once, honestly.
        list = list.child(
            text("modulation feed disconnected — displayed values are the base, not live modulation")
                .font(CAPTION)
                .color(t.warning)
                .key("manifold-modulation-disconnected")
                .role("status"),
        );
    }
    for slot in 0..params.len() {
        // U28: the entry target is exact — an insert entry session must
        // never morph the primary row at the cursor into its entry field:
        // two fields sharing one buffer wage an autofocus war and steal
        // keystrokes from each other.
        let entering = matches!(
            editor.entry.as_ref().map(|e| &e.target),
            Some(super::state::EntryTarget::Primary)
        ) && editor.cursor == slot;
        // U24: support truth is exact. A control the connected device does
        // not support renders an explicit unsupported indication — present,
        // labeled, honest — never a control that merely pretends to write.
        if !control_supported(editor, params[slot].key) {
            // U48–50: when the draft carries a pending edit on this
            // unsupported control, the row offers the surgical revert —
            // the one repair path that loses nothing else.
            let pending = state
                .instances
                .iter()
                .find(|i| i.id == editor.instance)
                .is_some_and(|inst| inst.applied[slot] != editor.draft[slot]);
            list = list.child(control_row_unsupported::<S>(t, &params[slot], slot, editor.draft[slot], pending));
            continue;
        }
        if set.len() != params.len() {
            list = list.child(control_row_static(t, &params[slot], slot, editor.draft[slot], true));
            continue;
        }
        let control = &set[slot];
        if !set_valid || descriptor::row_kind(control) == RowKind::InertText {
            // Invalid or unknown-metadata controls are inspection-only text
            // in key order — no mutation path exists for them.
            list = list.child(control_row_static(t, &params[slot], slot, editor.draft[slot], true));
        } else if entering {
            list = list.child(entry_row::<S>(state, t, slot));
        } else {
            list = list.child(control_row::<S>(state, t, slot, control));
        }
    }
    list
}

/// The interaction contract for one descriptor row: click or arrows step,
/// shift-arrows fine-step, drag positions, double-click or Delete resets,
/// Enter or a printable character opens exact entry. The row's accessible
/// value is the exact physical readout.
fn control_row<S: Host + 'static>(state: &State, t: Tokens, slot: usize, control: &ControlDescriptor) -> El {
    let editor = state.editor.as_ref().expect("row needs a session");
    let p = &params_for(editor.family)[slot];
    let entry_focus_key = format!("manifold-entry-{}", p.key);
    let value = editor.draft[slot];
    let readout = control.readout(value);
    let fraction = control.fraction(value);
    let selected = editor.cursor == slot;
    let key = format!("manifold-param-{}", p.key);
    // Lane/base distinction: edits always target the persisted base. Lane
    // state shows only when the host supplied it; decay and brightness are
    // the discovered automation surface and say so.
    let modulation_note = if editor.modulation_connected {
        editor.modulation.get(p.key).map(|m| {
            let sign = if m.value >= 0.0 { "+" } else { "" };
            format!("mod {sign}{:.2} (host t{})", m.value, m.stamp)
        })
    } else {
        None
    };
    let lane_note = match editor.lanes.get(p.key) {
        Some(lane) if lane.exists => {
            let mut text_note = if lane.active {
                "lane active — editing base".to_owned()
            } else {
                "lane present, inactive — editing base".to_owned()
            };
            if let Some(v) = lane.supplied_value {
                text_note = format!("{text_note} · lane at {}", control.readout(v));
            }
            Some((text_note, t.accent))
        }
        _ if super::state::automatable_first(p.key) => {
            Some(("automatable".to_owned(), t.secondary))
        }
        _ => None,
    };
    let face = col()
        .key(key)
        .role("slider")
        .label(p.label)
        .a11y_value(readout.clone())
        .range_value(value as f64, p.min as f64, p.max as f64)
        .range_step(p.step as f64)
        .help(format!(
            "{} Arrows step, Shift+arrows fine step, drag positions. Enter types an exact value; Delete or double-click resets to {}.",
            p.help,
            p.readout(p.default),
        ))
        .gap(S1)
        .padding(S2)
        .fill(if selected { t.raised } else { t.panel })
        .radius(6.0)
        .border(1.0, if selected { t.accent } else { t.stroke })
        .child(
            row()
                .center_y()
                .gap(S2)
                .child(text(p.label).font(LABEL).color(t.text).w(110.0))
                .child(track(t, fraction).grow(1.0))
                .child(
                    text(readout)
                        .font(NUMBER)
                        .color(t.accent)
                        .w(76.0),
                ),
        );
    let face = if let Some((note, color)) = lane_note {
        face.child(
            text(note)
                .font(CAPTION)
                .color(color)
                .key(format!("manifold-lane-{}", p.key)),
        )
    } else {
        face
    };
    let face = if let Some(note) = modulation_note {
        face.child(
            text(note)
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("manifold-mod-{}", p.key))
                .role("note"),
        )
    } else {
        face
    };
    // Articulation disclosure (U18), derived deterministically from the
    // draft value — never a fabricated reading. Verified against the real
    // adapter: a plucked note excites the resonator regardless of pressure,
    // while a bowed note-on scales the continuous bow input by the control
    // value (times velocity), so at exactly zero pressure bowed notes are
    // silent and only the pluck sounds. Above zero both articulations are
    // available — a hybrid state.
    let face = if p.key == "bowPressure" {
        let note = if value == 0.0 {
            "Pluck only — bowed notes silent at zero pressure"
        } else {
            "Hybrid — plucked and bowed articulations"
        };
        face.child(
            text(note)
                .font(CAPTION)
                .color(t.secondary)
                .key("manifold-articulation")
                .role("note"),
        )
    } else {
        face
    };
    t.interactive(face)
        .focus_selected(selected)
        .instant_changes()
        .on_step(move |s: &mut S, delta, _| {
            dispatch(
                s,
                Action::Step {
                    param: slot,
                    delta: delta as f32,
                    fine: false,
                },
            )
        })
        .on_set_value(move |s: &mut S, v, _| {
            dispatch(
                s,
                Action::SetExact {
                    param: slot,
                    value: v as f32,
                },
            );
        })
        .on_drag(move |s: &mut S, d, tx| {
            tx.instant();
            if d.phase == Phase::Down {
                d.data = value;
            }
            if d.clicks == 2 {
                dispatch(s, Action::ResetParam(slot));
                return;
            }
            if d.cancelled() {
                dispatch(
                    s,
                    Action::SetExact {
                        param: slot,
                        value: d.data,
                    },
                );
                return;
            }
            // Horizontal drag: full travel across 240 logical points.
            let span = p.max - p.min;
            let next = p.clamp(d.data + (d.dx / 240.0) * span);
            dispatch(
                s,
                Action::SetExact {
                    param: slot,
                    value: next,
                },
            );
        })
        .on_key_preview(move |s: &mut S, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            match ev.key {
                Key::Enter => {
                    dispatch(
                        s,
                        Action::BeginEntry {
                            param: slot,
                            seed: String::new(),
                        },
                    );
                    tx.focus(entry_focus_key.clone(), true);
                    tx.instant();
                    true
                }
                Key::Delete | Key::Backspace => {
                    dispatch(s, Action::ResetParam(slot));
                    true
                }
                Key::Up if ev.mods.shift => {
                    dispatch(
                        s,
                        Action::Step {
                            param: slot,
                            delta: 1.0,
                            fine: true,
                        },
                    );
                    true
                }
                Key::Down if ev.mods.shift => {
                    dispatch(
                        s,
                        Action::Step {
                            param: slot,
                            delta: -1.0,
                            fine: true,
                        },
                    );
                    true
                }
                Key::Text(ref typed)
                    if typed.chars().count() == 1 && !typed.contains(char::is_control) =>
                {
                    dispatch(
                        s,
                        Action::BeginEntry {
                            param: slot,
                            seed: typed.clone(),
                        },
                    );
                    tx.focus(entry_focus_key.clone(), true);
                    tx.instant();
                    true
                }
                // Arrows adjust the value through the focus step handler;
                // Page Up/Down walk the control cursor, matching the shared
                // instrument keyboard contract.
                Key::PageUp => {
                    dispatch(s, Action::MoveCursor(-1));
                    focus_cursor::<S>(s, tx);
                    true
                }
                Key::PageDown => {
                    dispatch(s, Action::MoveCursor(1));
                    focus_cursor::<S>(s, tx);
                    true
                }
                _ => false,
            }
        })
}

/// Move keyboard focus to the cursor's row after Page Up/Down navigation so
/// the roving stop and focus can never diverge.
fn focus_cursor<S: Host + 'static>(s: &mut S, tx: &mut rune::Tx) {
    if let Some(editor) = s.manifold().editor.as_ref() {
        let params = params_for(editor.family);
        if let Some(p) = params.get(editor.cursor) {
            let key = format!("manifold-param-{}", p.key);
            tx.focus(key, true);
        }
    }
}

/// U51/U54: focus target after a repair unmounts its button. The cursor
/// row is the target when the cursor rests on a supported control; when it
/// does not (support can narrow underneath a parked cursor), the first
/// supported row; and when NO control is supported at all, the labeled
/// controls group — focusable exactly in that state, so keyboard focus
/// always lands on a real mounted element with a meaningful accessible
/// name, never on a key that no longer exists.
fn focus_after_repair<S: Host + 'static>(s: &mut S, tx: &mut rune::Tx) {
    if let Some(editor) = s.manifold().editor.as_ref() {
        let params = params_for(editor.family);
        if let Some(p) = params.get(editor.cursor).filter(|p| control_supported(editor, p.key)) {
            tx.focus(format!("manifold-param-{}", p.key), true);
            return;
        }
        if let Some(p) = params.iter().find(|q| control_supported(editor, q.key)) {
            tx.focus(format!("manifold-param-{}", p.key), true);
            return;
        }
        tx.focus("manifold-controls".to_owned(), true);
    }
}

/// Inert presentation of one control: exact value visible, every mutation
/// path disabled.
fn control_row_static(t: Tokens, p: &super::descriptor::Param, _slot: usize, value: f32, disabled: bool) -> El {
    let readout = p.readout(value);
    col()
        .key(format!("manifold-inert-{}", p.key))
        .gap(S1)
        .padding(S2)
        .fill(t.panel)
        .radius(6.0)
        .border(1.0, t.stroke)
        .disabled(disabled)
        .child(
            row()
                .center_y()
                .gap(S2)
                .child(text(p.label).font(LABEL).color(t.secondary).w(110.0))
                .child(track(t, p.fraction(value)).grow(1.0))
                .child(text(readout).font(NUMBER).color(t.secondary).w(76.0)),
        )
}

/// U24: explicit unsupported indication. The control is visible with its
/// label and last applied value — nothing is hidden — but it is inert by
/// construction: no focus stop, no mutation path, and the caption says
/// exactly why. Reducer-level refusal backs this up even if input were
/// synthesized against it.
fn control_row_unsupported<S: Host + 'static>(t: Tokens, p: &super::descriptor::Param, slot: usize, value: f32, pending_edit: bool) -> El {
    // U33: keyboard/screen-reader inspection happens through the accessible
    // group description — the row is never a tab stop (inert), but browsing
    // assistive technology hears the exact current value and range, so the
    // unsupported truth is fully inspectable without focus.
    // U51: `.disabled(true)` cascades focusability removal onto children,
    // which would make the repair button keyboard-unreachable exactly when
    // it exists. While no edit pends there is nothing to operate and the
    // row stays fully disabled; once the repair affordance mounts, the row
    // keeps its dimmed presentation through color alone so the button can
    // take keyboard focus. The row itself never gains a mutation path.
    let mut row_el = col()
        .key(format!("manifold-unsupported-{}", p.key))
        .role("group")
        .gap(S1)
        .padding(S2)
        .fill(t.panel)
        .radius(6.0)
        .border(1.0, t.stroke)
        .disabled(!pending_edit)
        .label(format!("{} — not supported by this device", p.label))
        .description(format!(
            "current value {}, range {}..={}, control unavailable because the connected device does not support it",
            p.readout(value),
            p.min,
            p.max,
        ))
        .child(
            row()
                .center_y()
                .gap(S2)
                .child(text(p.label).font(LABEL).color(t.secondary).w(110.0))
                .child(track(t, p.fraction(value)).grow(1.0))
                .child(text(p.readout(value)).font(NUMBER).color(t.secondary).w(76.0)),
        )
        .child(
            text(format!("{} is not supported by this device", p.key))
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("manifold-unsupported-caption-{}", p.key))
                .role("note"),
        );
    if pending_edit {
        // U48–50: the surgical repair affordance — visible only while an
        // unsaved edit actually pends on the unsupported control. The row
        // itself stays inert; the button is the single keyed stop.
        let caption = format!(
            "Revert unsaved {} edit — restores the device value without writing",
            p.label
        );
        row_el = row_el.child(
            button::<S>(t, "Revert unsaved edit", true)
                .key(format!("manifold-revert-{}", p.key))
                .label(caption)
                .on_press(move |s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::RevertDraftEdit(slot));
                    focus_after_repair::<S>(s, tx);
                }),
        );
    }
    row_el
}

/// The exact-entry row replaces the slider while typing: the field owns
/// focus, Enter commits (exact refusal shows inline), Escape cancels.
fn entry_row<S: Host + 'static>(state: &State, t: Tokens, slot: usize) -> El {
    let editor = state.editor.as_ref().expect("entry needs a session");
    let p = &params_for(editor.family)[slot];
    let row_focus_key = format!("manifold-param-{}", p.key);
    let row_focus_key_escape = row_focus_key.clone();
    let entry = editor.entry.as_ref().expect("entry row needs an entry");
    let error = entry.error.clone();
    let field = text_input(&editor.entry_edit, NUMBER)
        .key(format!("manifold-entry-{}", p.key))
        .label(format!("{} exact value", p.label))
        .single_line()
        .autofocus()
        .max_len(24)
        .h(28.0)
        .grow(1.0)
        .padding(6.0)
        .fill(t.background)
        .border(1.0, t.accent)
        .radius(4.0)
        .color(t.text)
        .caret_color(t.accent)
        .placeholder(
            match p.unit {
                Some(unit) => format!("{}..={} {}", p.min, p.max, unit),
                None => format!("{}..={}", p.min, p.max),
            },
            t.secondary,
        )
        .on_edit(move |s: &mut S| {
            // The entry text lives in module state; editing writes it
            // directly so what-you-type is exactly what commits.
            &mut s
                .manifold_mut()
                .editor
                .as_mut()
                .expect("entry editor")
                .entry_edit
        })
        .on_submit(move |s: &mut S, tx| {
            dispatch(s, Action::CommitEntry);
            // Keyboard continuity: the entry field unmounts on commit, so
            // focus must return to the control row explicitly — a stranded
            // stop would end the beginner's keyboard flow right here.
            tx.focus(row_focus_key.clone(), true);
        })
        .on_input_key(move |s: &mut S, event, tx| match event.key {
            Key::Escape => {
                dispatch(s, Action::CancelEntry);
                tx.focus(row_focus_key_escape.clone(), true);
                true
            }
            _ => false,
        });
    let mut rowface = col()
        .key(format!("manifold-entry-row-{}", p.key))
        .gap(S1)
        .padding(S2)
        .fill(t.raised)
        .radius(6.0)
        .border(1.0, t.accent)
        .child(
            row()
                .center_y()
                .gap(S2)
                .child(text(p.label).font(LABEL).color(t.text).w(110.0))
                .child(field),
        );
    if let Some(error) = error {
        rowface = rowface.child(text(error).font(CAPTION).color(t.danger));
    }
    rowface
}

/// Horizontal fraction track: filled portion in accent, remainder in stroke,
/// laid out by grow weights so no canvas or manual measurement is needed.
fn track(t: Tokens, fraction: f32) -> El {
    let f = fraction.clamp(0.0, 1.0).max(0.001);
    row()
        .h(6.0)
        .center_y()
        .child(
            el().h(6.0).grow(f).fill(t.accent).radius(3.0),
        )
        .child(el().h(6.0).grow((1.0 - f).max(0.001)).fill(t.stroke).radius(3.0))
}

fn commit_row<S: Host + 'static>(state: &State, t: Tokens) -> El {
    let editor = state.editor.as_ref().expect("commit row needs a session");
    let instance = state.instance(editor.instance);
    let dirty = instance.map(|i| editor.dirty(i)).unwrap_or(false);
    let stale = editor.stale;
    let can_undo = !editor.undo.is_empty() && !stale;
    let can_redo = !editor.redo.is_empty() && !stale;
    row()
        .key("manifold-commit")
        .center_y()
        .gap(S2)
        .child({
            let b = button::<S>(t, "Apply", dirty && !stale)
                .help("Commit the draft to the instrument");
            if dirty && !stale {
                b.on_press(|s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::Apply);
                    focus_after_repair::<S>(s, tx);
                })
            } else {
                b
            }
        })
        .child({
            let b = button::<S>(t, "Cancel", dirty)
                .help("Discard the draft; nothing was written yet");
            if dirty {
                b.on_press(|s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::Cancel);
                    // U69: the button disables under focus — land the
                    // musician on the editing surface deliberately.
                    focus_after_repair::<S>(s, tx);
                })
            } else {
                b
            }
        })
        .child({
            // U20: print availability is host-certified. Unavailable print
            // stays visible but disabled, and its exact reason is the
            // control's accessible help — never silently inert.
            let (print_enabled, print_help) = match instance.map(|i| &i.print_availability) {
                Some(super::state::PrintAvailability::Available) => {
                    (true, "Print the instrument's output to audio".to_owned())
                }
                Some(super::state::PrintAvailability::Unavailable { reason }) => {
                    (false, format!("Print unavailable: {reason}"))
                }
                None => (false, "Print unavailable: no instance".to_owned()),
            };
            let b = button::<S>(t, "Print", print_enabled).help(&print_help);
            if print_enabled {
                b.on_press(|s: &mut S| dispatch(s, Action::RequestPrint))
            } else {
                b
            }
        })
        .child(spacer())
        .child({
            let b = button::<S>(t, "Undo", can_undo);
            if can_undo {
                b.on_press(|s: &mut S| dispatch(s, Action::Undo))
            } else {
                b
            }
        })
        .child({
            let b = button::<S>(t, "Redo", can_redo);
            if can_redo {
                b.on_press(|s: &mut S| dispatch(s, Action::Redo))
            } else {
                b
            }
        })
}

fn side_section<S: Host + 'static>(state: &State, t: Tokens, compact: bool) -> El {
    let editor = state.editor.as_ref().expect("side needs a session");
    let instance = state.instance(editor.instance);
    let dirty = instance.map(|i| editor.dirty(i)).unwrap_or(false);
    let visible = state.visible_presets();
    let mut list = col()
        .key("manifold-presets")
        .role("listbox")
        .label("Presets — development fixture content")
        .gap(S1)
        .child(
            text("Presets")
                .font(LABEL)
                .color(t.secondary)
                .px(S1).py(S1),
        );

    // Unified search + favorites filter: one surface, both compose. Search
    // text edits directly into module state; Up/Down walk the visible list
    // and Enter chooses the highlight (with dirty protection intact).
    let search = text_input(&state.preset_search, CAPTION)
        .key("manifold-preset-search")
        .label("Search presets")
        .single_line()
        .max_len(64)
        .h(26.0)
        .grow(1.0)
        .padding(5.0)
        .fill(t.background)
        .border(1.0, t.stroke)
        .radius(4.0)
        .color(t.text)
        .caret_color(t.accent)
        .placeholder("Search presets…", t.secondary)
        .on_edit(move |s: &mut S| &mut s.manifold_mut().preset_search)
        .on_input_change(|s: &mut S, _tx| {
            s.manifold_mut().list_cursor = 0;
        })
        .on_input_key(move |s: &mut S, event, _tx| match event.key {
            Key::Down => {
                dispatch(s, Action::MoveListCursor(1));
                true
            }
            Key::Up => {
                dispatch(s, Action::MoveListCursor(-1));
                true
            }
            Key::Enter => {
                dispatch(s, Action::ChooseHighlighted);
                true
            }
            _ => false,
        });
    let fav_active = state.favorites_only;
    let fav_toggle = {
        let face = row()
            .key("manifold-favorites-only")
            .role("button")
            .label(if fav_active {
                "Show all presets"
            } else {
                "Show favorites only"
            })
            .center()
            .h(26.0)
            .px(S2)
            .radius(4.0)
            .border(1.0, if fav_active { t.accent } else { t.stroke })
            .fill(if fav_active { t.raised } else { t.panel })
            .child(
                text(if fav_active { "★ Favorites" } else { "☆ All" })
                    .font(CAPTION)
                    .color(if fav_active { t.accent } else { t.secondary }),
            );
        t.interactive(face)
            .press_on_return()
            .checked(fav_active)
            .help("Restrict the list to starred presets")
            .on_press(|s: &mut S| dispatch(s, Action::ToggleFavoritesOnly))
    };
    list = list.child(row().center_y().gap(S1).child(search).child(fav_toggle));

    if visible.is_empty() {
        list = list.child(
            text("No presets match.")
                .font(CAPTION)
                .color(t.secondary)
                .px(S1).py(S1),
        );
    }
    for (position, (real, preset)) in visible.iter().enumerate() {
        let real = *real;
        let name = preset.name.clone();
        let starred = preset.favorite;
        let highlighted = position == state.list_cursor;
        let rowface = row()
            .key(format!("manifold-preset-{real}"))
            .role("option")
            .label(format!(
                "{}{}",
                preset.name,
                if starred { ", favorite" } else { "" }
            ))
            .center_y()
            .gap(S2)
            .padding(S2)
            .fill(if highlighted { t.raised } else { t.panel })
            .radius(6.0)
            .border(1.0, if highlighted { t.accent } else { t.stroke })
            .child(
                text(if starred { "★" } else { "☆" })
                    .font(LABEL)
                    .color(if starred { t.accent } else { t.secondary }),
            )
            .child(text(name).font(LABEL).color(t.text).grow(1.0));
        let rowface = t
            .interactive(rowface)
            .focus_selected(highlighted)
            .on_press(move |s: &mut S| {
                dispatch(s, Action::SelectPreset(real));
            });
        let star_label: &'static str = if starred { "Unstar" } else { "Star" };
        let star = {
            let face = row()
                .key(format!("manifold-star-{real}"))
                .role("button")
                .label(star_label)
                .center()
                .h(24.0)
                .px(S2)
                .radius(4.0)
                .border(1.0, t.stroke)
                .fill(t.panel)
                .child(text(star_label).font(CAPTION).color(t.secondary));
            t.interactive(face)
                .press_on_return()
                .help("Toggle favorite")
                .on_press(move |s: &mut S| dispatch(s, Action::ToggleFavorite(real)))
        };
        let mut wrapped = row().center_y().gap(S1).child(rowface.grow(1.0)).child(star);
        if compact {
            wrapped = wrapped.child(el().w(0.0));
        }
        list = list.child(wrapped);
    }
    if dirty {
        list = list.child(
            text("Choosing a preset while edited asks before discarding.")
                .font(CAPTION)
                .color(t.secondary)
                .wrap(),
        );
    }
    list
}

/// Feedback bound only to host-supplied readings: no reading means an
/// explicit disconnected caption, never a fabricated meter.
fn feedback_strip(state: &State, t: Tokens) -> El {
    let editor = state.editor.as_ref().expect("feedback needs a session");
    let content = match editor.feedback {
        Some(feedback) => {
            let level = feedback
                .level_dbfs
                .map(|db| format!("level {db:.1} dBFS"))
                .unwrap_or_else(|| "level not measured".to_owned());
            let voices = feedback
                .voices
                .map(|v| format!("{v} voices"))
                .unwrap_or_else(|| "voice count not reported".to_owned());
            format!("Live readings — {level} · {voices}")
        }
        None => "No live readings — the host has not supplied any.".to_owned(),
    };
    row()
        .key("manifold-feedback")
        .px(S2).py(S1)
        .child(text(content).font(CAPTION).color(t.secondary))
}

fn button<S: Host + 'static>(t: Tokens, label: &'static str, enabled: bool) -> El {
    let face = row()
        .key(format!("manifold-btn-{label}"))
        .role("button")
        .label(label)
        .center()
        .h(28.0)
        .px(S3)
        .radius(5.0)
        .border(1.0, if enabled { t.stroke } else { t.panel })
        .fill(if enabled { t.raised } else { t.panel })
        .child(
            text(label)
                .font(LABEL)
                .color(if enabled { t.text } else { t.secondary }),
        );
    if enabled {
        t.interactive(face).press_on_return()
    } else {
        face.disabled(true)
    }
}

/// Color helper reserved for future reading visualization; unused for now
/// because no reading is ever fabricated.
#[allow(dead_code)]
fn reading_color(t: Tokens, supplied: bool) -> Color {
    if supplied { t.accent } else { t.secondary }
}


/// U23: exact geometry of grain position markers within the visible
/// window — (x, width) pairs in canvas coordinates for positions
/// intersecting the view, computed from true sample coordinates. Pure and
/// host-neutral so tests can pin the exact mapping.
pub fn grain_marker_geometry(
    wave: &Waveform,
    grains: &GrainPositions,
    width: f32,
) -> Vec<(f32, f32)> {
    let (vs, ve) = wave.view;
    let span = (ve - vs).max(1) as f32;
    grains
        .positions
        .iter()
        .filter(|&&(start, length)| start < ve && start + length > vs)
        .map(|&(start, length)| {
            let x = start.saturating_sub(vs) as f32 / span * width;
            let w = length as f32 / span * width;
            (x, w)
        })
        .collect()
}

/// U23: verification truth of the peaks — always visible, never implied.
fn peak_truth_badge(truth: PeakTruth, t: Tokens) -> El {
    let (label, color) = match truth {
        PeakTruth::Verified => ("peaks verified against content", t.ok),
        PeakTruth::Unverified => ("peaks not verified", t.secondary),
        PeakTruth::Stale => ("peaks no longer match the content", t.warning),
    };
    text(label)
        .font(CAPTION)
        .color(color)
        .key(format!("manifold-peak-truth-{label}"))
        .role("note")
}

/// U23: the bound clip line — identity plus staleness. Absent binding is an
/// honest standalone caption.
fn clip_line(editor: &super::Editor, t: Tokens) -> El {
    let (content, color) = match editor.clip.as_ref() {
        Some(clip) if clip_stale(editor) => (
            format!(
                "Clip: {} — changed outside this editor; region editing is blocked until refreshed",
                clip.name
            ),
            t.warning,
        ),
        Some(clip) => (format!("Clip: {}", clip.name), t.secondary),
        None => (
            "No clip linked — data-only navigation, nothing is written to a clip".to_owned(),
            t.secondary,
        ),
    };
    text(content)
        .font(CAPTION)
        .color(color)
        .key("manifold-clip-line")
        .role("note")
        .wrap()
}

/// U23: grain positions caption — exact count or honest absence, with
/// staleness disclosed when the positions predate the current region.
fn grains_line(editor: &super::Editor, effective: (u64, u64), t: Tokens) -> El {
    let (content, color) = match editor.grains.as_ref() {
        Some(grains) if grains.computed_for != effective => (
            format!(
                "{} grain positions — computed for region {}..={}, not the current one",
                grains.positions.len(),
                grains.computed_for.0,
                grains.computed_for.1,
            ),
            t.warning,
        ),
        Some(grains) => (
            format!("{} true grain positions", grains.positions.len()),
            t.secondary,
        ),
        None => ("No grain positions supplied".to_owned(), t.secondary),
    };
    text(content)
        .font(CAPTION)
        .color(color)
        .key("manifold-grains-line")
        .role("note")
        .wrap()
}

/// U23: the staged-draft row — visible only while a draft exists, with the
/// exact apply/cancel pair. Cancel restores the supplied baseline byte
/// exactly; apply is the one emission point for real clip content.
fn draft_row<S: Host + 'static>(editor: &super::Editor, t: Tokens) -> El {
    let Some(draft) = editor.region_draft else {
        return col().key("manifold-region-draft-none");
    };
    let apply = {
        let face = row()
            .key("manifold-region-apply")
            .role("button")
            .label("Apply region")
            .center()
            .h(24.0)
            .px(S2)
            .radius(4.0)
            .border(1.0, t.accent)
            .fill(t.raised)
            .child(text("Apply region").font(CAPTION).color(t.accent));
        t.interactive(face)
            .press_on_return()
            .on_press(|s: &mut S| dispatch(s, Action::ApplyRegion))
    };
    let cancel = {
        let face = row()
            .key("manifold-region-cancel")
            .role("button")
            .label("Cancel region edit")
            .center()
            .h(24.0)
            .px(S2)
            .radius(4.0)
            .border(1.0, t.stroke)
            .fill(t.panel)
            .child(text("Cancel").font(CAPTION).color(t.secondary));
        t.interactive(face)
            .press_on_return()
            .on_press(|s: &mut S| dispatch(s, Action::CancelRegion))
    };
    row()
        .key("manifold-region-draft")
        .role("group")
        .label(format!(
            "Staged region {}..={} — not applied",
            draft.0, draft.1
        ))
        .center_y()
        .gap(S2)
        .child(
            text(format!("staged {}..={} — not applied", draft.0, draft.1))
                .font(CAPTION)
                .color(t.warning),
        )
        .child(apply)
        .child(cancel)
}

/// Data-only waveform/region navigation: renders exactly the supplied peak
/// data within the visible window, the region as an overlay, and keyboard
/// navigation — `[`/`]` nudge region edges sample-exactly, arrows scroll,
/// `+`/`-` zoom. With no supplied data the honest empty state renders;
/// nothing is ever fabricated. All values are display-only development
/// fixture content in this harness.
fn waveform_section<S: Host + 'static>(s: &S, state: &State, t: Tokens) -> El {
    let editor = state.editor.as_ref().expect("waveform needs a session");
    let Some(wave) = editor.waveform.as_ref() else {
        return col()
            .key("manifold-waveform-empty")
            .role("note")
            .label("No waveform data supplied")
            .child(
                text("No waveform data supplied — region navigation is unavailable.")
                    .font(CAPTION)
                    .color(t.secondary),
            );
    };

    let width = 720.0_f32;
    let height = 96.0_f32;
    let (vs, ve) = wave.view;
    let span = (ve - vs).max(1) as f32;
    let bins = wave.peaks.len();
    let mut shape = Shape::new();
    // Peak bars: each bin covers a sample range; only bins intersecting the
    // visible window draw, positioned by their true sample coordinates.
    for (bin, &(min, max)) in wave.peaks.iter().enumerate() {
        let bin_start = bin as u64 * wave.sample_count / bins as u64;
        let bin_end = (bin + 1) as u64 * wave.sample_count / bins as u64;
        if bin_end <= vs || bin_start >= ve {
            continue;
        }
        let x = (bin_start.saturating_sub(vs)) as f32 / span * width;
        let bw = ((bin_end - bin_start) as f32 / span * width).max(1.0) * 0.8;
        let mid = height / 2.0;
        let half = (max - min) / 2.0 * mid;
        let center = mid - (max + min) / 2.0 * mid;
        shape = shape.rect([x, center - half, bw, half * 2.0], t.secondary);
    }
    // Region overlay, positioned by true sample coordinates. While a
    // staged draft exists the overlay shows the draft — what the musician
    // is actually editing — with the applied truth still readable behind it.
    let effective = editor_region_effective(wave.region, editor.region_draft);
    let rx = effective.0.saturating_sub(vs) as f32 / span * width;
    let rw = (effective.1 - effective.0) as f32 / span * width;
    shape = shape.rect(
        [rx.max(0.0), 0.0, rw.min(width), height],
        t.accent.alpha(if editor.region_draft.is_some() { 0.30 } else { 0.18 }),
    );

    // U23: true grain position markers — vertical ticks at exact supplied
    // sample positions, never synthesized. Fresh positions draw in the
    // accent color; positions computed for a different region than the
    // current one draw dimmed because they no longer describe what the
    // musician is looking at.
    if let Some(grains) = editor.grains.as_ref() {
        let stale_positions = grains.computed_for != effective;
        let color = if stale_positions {
            t.secondary.alpha(0.45)
        } else {
            t.accent.alpha(0.85)
        };
        for (x, _len_x) in grain_marker_geometry(wave, grains, width) {
            shape = shape.rect([x, 0.0, 1.5, height], color);
        }
    }

    let readout = format!(
        "region {}..={} of {} samples · view {}..={}",
        effective.0, effective.1, wave.sample_count, wave.view.0, wave.view.1,
    );
    let nudge = span as i64 / 100;
    let nudge = nudge.max(1);

    col()
        .key("manifold-waveform")
        .role("group")
        .label("Waveform region navigation — development fixture data")
        .gap(S1)
        .child(
            // U-D: the fixture label is honest in both directions — it shows
            // only while the host is actually unconnected. A connected host
            // supplying real sample data never gets lied to.
            text(if s.development_fixture() {
                "GENERATED FIXTURE — data-only, no audio"
            } else {
                "data-only view — no audio playback in this panel"
            })
            .font(CAPTION)
            .color(if s.development_fixture() { t.warning } else { t.secondary }),
        )
        .child(
            canvas(shape.view_box(width, height))
                .size(width, height)
                .key("manifold-waveform-canvas"),
        )
        .child(
            text(readout)
                .font(NUMBER)
                .color(t.accent)
                .key("manifold-waveform-readout")
                .role("note"),
        )
        .child(peak_truth_badge(editor.peak_truth, t))
        .child(clip_line(editor, t))
        .child(grains_line(editor, effective, t))
        .child(draft_row::<S>(editor, t))
        .child(
            text("[ / ] trim region edges · { / } extend · arrows scroll · +/- zoom")
                .font(CAPTION)
                .color(t.secondary),
        )
        .focusable(true)
        .on_key_preview(move |s: &mut S, ev, _tx| {
            use super::Action::*;
            let action = match ev.key {
                // Trim semantics: [ trims the start inward, ] trims the end
                // inward; shifted { } extend the edge outward.
                Key::Text(ref t) if t == "[" => Some(NudgeRegion { edge_start: true, delta: nudge }),
                Key::Text(ref t) if t == "{" => Some(NudgeRegion { edge_start: true, delta: -nudge }),
                Key::Text(ref t) if t == "]" => Some(NudgeRegion { edge_start: false, delta: -nudge }),
                Key::Text(ref t) if t == "}" => Some(NudgeRegion { edge_start: false, delta: nudge }),
                Key::Left => Some(ScrollView(-0.1)),
                Key::Right => Some(ScrollView(0.1)),
                Key::Text(ref t) if t == "+" || t == "=" => Some(ZoomView(0.8)),
                Key::Text(ref t) if t == "-" => Some(ZoomView(1.25)),
                _ => None,
            };
            if let Some(action) = action {
                dispatch(s, action);
                true
            } else {
                false
            }
        })
}


/// U09 dirty-instance handover: an armed switch is modal until the musician
/// explicitly keeps the draft (parked for return) or discards it.
fn instance_switch_guard<S: Host + 'static>(state: &State, t: Tokens) -> El {
    let name = state
        .pending_instance_switch
        .and_then(|id| state.instances.iter().find(|i| i.id == id))
        .map(|i| i.name.clone())
        .unwrap_or_default();
    row()
        .key("manifold-instance-switch-guard")
        .role("alertdialog")
        .label("Unsaved edits on this instrument")
        .center_y()
        .gap(S3)
        .padding(S3)
        .fill(t.panel)
        .border(1.0, t.warning)
        .radius(6.0)
        .child(
            text(format!(
                "You have unsaved edits. Switching to \"{name}\" — keep the draft for later, or discard it?"
            ))
            .font(CAPTION)
            .color(t.text)
            .wrap(),
        )
        .child(spacer())
        .child(
            button::<S>(t, "Keep draft", true)
                .on_press(|s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::ResolveInstanceSwitch { keep: true });
                    focus_after_repair::<S>(s, tx);
                }),
        )
        .child(
            button::<S>(t, "Discard draft", true)
                .on_press(|s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::ResolveInstanceSwitch { keep: false });
                    focus_after_repair::<S>(s, tx);
                }),
        )
}


// === U25 descriptor-driven insert editor =================================

/// The insert chain section: every insert renders from its effect
/// descriptor — header with exact bypass truth, keyed parameter rows with
/// steppers and exact readouts, automation discovery badges only where the
/// host certified them. An absent chain is an honest empty state; an
/// unknown effect type renders inert with its identity visible, never
/// fabricated controls.
fn inserts_section<S: Host + 'static>(state: &State, t: Tokens) -> El {
    let editor = state.editor.as_ref().expect("inserts need a session");
    let mut section = col()
        .key("manifold-inserts")
        .role("group")
        .label("Insert effects")
        .gap(S2);
    // Inserts are a host-supplied feature of the device chain: when the
    // host supplies nothing there is simply no insert UI — nothing exists
    // that could be hidden, so the honest presentation is no section at all.
    // This also keeps the panel layout stable for instruments without chains.
    let Some(chain) = state.insert_chains.get(&editor.instance) else {
        return section;
    };
    if chain.inserts.is_empty() {
        return section;
    }
    for insert in &chain.inserts {
        let slot = insert.slot;
        let mut card = col()
            .key(format!("manifold-insert-{slot}"))
            .gap(S1)
            .padding(S2)
            .fill(t.panel)
            .radius(6.0)
            .border(1.0, t.stroke);
        let Some(desc) = super::insert::effect(&insert.type_key) else {
            // Unknown effect type: identity visible, explicitly inert.
            card = card.child(
                text(format!("{} — unknown effect, controls unavailable", insert.type_key))
                    .font(LABEL)
                    .color(t.warning)
                    .key(format!("manifold-insert-{slot}-unknown"))
                    .role("alert"),
            );
            section = section.child(card);
            continue;
        };
        // Header: effect name in chain order + bypass as explicit typed
        // state. The toggle shows the current certified truth; pressing it
        // emits the target state, never a blind flip.
        let bypass_face = row()
            .key(format!("manifold-insert-{slot}-bypass"))
            .role("switch")
            .label(format!("{} bypass", desc.name))
            .center()
            .h(24.0)
            .px(S2)
            .radius(4.0)
            .border(1.0, if insert.bypassed { t.warning } else { t.stroke })
            .fill(if insert.bypassed { t.warning.alpha(0.25) } else { t.raised })
            .child(
                text(if insert.bypassed { "Bypassed" } else { "Active" })
                    .font(CAPTION)
                    .color(t.text),
            );
        card = card.child(
            row()
                .center_y()
                .gap(S2)
                .child(
                    text(format!("{} · slot {}", desc.name, slot))
                        .font(LABEL)
                        .color(if insert.bypassed { t.secondary } else { t.text }),
                )
                .child(spacer())
                .child(
                    t.interactive(bypass_face)
                        .press_on_return()
                        .checked(insert.bypassed)
                        .on_press(move |s: &mut S| dispatch(s, Action::ToggleInsertBypass { slot })),
                ),
        );
        if insert.bypassed {
            card = card.child(
                text("bypassed — parameters editable, effect not in the signal path")
                    .font(CAPTION)
                    .color(t.secondary)
                    .key(format!("manifold-insert-{slot}-bypassed-note"))
                    .role("note"),
            );
        }
        // Parameter rows derive from the descriptor — never from position
        // or fabrication.
        for (param_index, p) in desc.params.iter().enumerate() {
            let value = insert.values.get(param_index).copied().unwrap_or(p.default);
            let automatable = insert.automatable.contains(p.key);
            let row_key = format!("manifold-insert-{slot}-param-{}", p.key);
            // U28: exact numeric entry — when this row owns the entry
            // session it morphs into the entry field, exactly like the
            // primary controls. Insert commits are live-processing
            // adjustments: they emit per commit, never draft-gated.
            let entering = matches!(
                editor.entry.as_ref().map(|e| &e.target),
                Some(super::state::EntryTarget::Insert { slot: s, param: pi })
                    if *s == slot && *pi == param_index
            );
            if entering {
                card = card.child(insert_entry_row::<S>(state, t, slot, param_index, p, &row_key));
                continue;
            }
            let entry_focus_key = format!("manifold-insert-entry-{slot}-{}", p.key);
            let mut param_row = row()
                .key(row_key.clone())
                .center_y()
                .gap(S2)
                .child(text(p.label).font(LABEL).color(t.secondary).w(110.0))
                .child(track(t, p.fraction(value)).grow(1.0))
                .child(
                    text(p.readout(value))
                        .font(NUMBER)
                        .color(t.accent)
                        .w(90.0)
                        .key(format!("{row_key}-readout")),
                );
            if automatable {
                param_row = param_row.child(
                    text("automatable")
                        .font(CAPTION)
                        .color(t.secondary)
                        .key(format!("{row_key}-automatable"))
                        .role("note"),
                );
            }
            // Steppers: keyed, exact descriptor steps, fine with shift at
            // the reducer layer through the same action.
            for (sign, label, key_suffix) in [(-1.0f32, "−", "down"), (1.0f32, "+", "up")] {
                let face = row()
                    .key(format!("{row_key}-{key_suffix}"))
                    .role("button")
                    .label(format!("{} {}", p.label, if sign < 0.0 { "down" } else { "up" }))
                    .center()
                    .h(24.0)
                    .w(24.0)
                    .radius(4.0)
                    .border(1.0, t.stroke)
                    .fill(t.raised)
                    .child(text(label).font(CAPTION).color(t.text));
                param_row = param_row.child(
                    t.interactive(face)
                        .press_on_return()
                        .on_press(move |s: &mut S| {
                            dispatch(s, Action::StepInsertParam {
                                slot,
                                param: param_index,
                                delta: sign,
                                fine: false,
                            })
                        }),
                );
            }
            // U28: the row itself is the exact-entry surface — click or
            // Enter opens entry, a printable character seeds it, arrows
            // step (shift fine), Delete resets, exactly like the primary
            // control contract. The steppers keep their own presses.
            card = card.child(
                t.interactive(
                    param_row
                        .role("slider")
                        .label(format!("{} insert {}", desc.name, p.label))
                        .a11y_value(p.readout(value))
                        .range_value(value as f64, p.min as f64, p.max as f64)
                        .range_step(p.step as f64),
                )
                .instant_changes()
                .on_press(move |s: &mut S| {
                    // Press-to-type: pointer musicians open exact entry by
                    // pressing the row body; the stepper buttons keep their
                    // own presses because they hit-test above the row. The
                    // entry field autofocuses when it mounts.
                    dispatch(s, Action::BeginInsertEntry {
                        slot,
                        param: param_index,
                        seed: String::new(),
                    });
                })
                .on_key_preview(move |s: &mut S, ev, tx| {
                    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                        return false;
                    }
                    match ev.key {
                        Key::Enter => {
                            dispatch(s, Action::BeginInsertEntry {
                                slot,
                                param: param_index,
                                seed: String::new(),
                            });
                            tx.focus(entry_focus_key.clone(), true);
                            tx.instant();
                            true
                        }
                        Key::Delete | Key::Backspace => {
                            dispatch(s, Action::ResetInsertParam {
                                slot,
                                param: param_index,
                            });
                            true
                        }
                        Key::Up => {
                            dispatch(s, Action::StepInsertParam {
                                slot,
                                param: param_index,
                                delta: 1.0,
                                fine: ev.mods.shift,
                            });
                            true
                        }
                        Key::Down => {
                            dispatch(s, Action::StepInsertParam {
                                slot,
                                param: param_index,
                                delta: -1.0,
                                fine: ev.mods.shift,
                            });
                            true
                        }
                        Key::Text(ref typed)
                            if typed.chars().count() == 1 && !typed.contains(char::is_control) =>
                        {
                            dispatch(s, Action::BeginInsertEntry {
                                slot,
                                param: param_index,
                                seed: typed.clone(),
                            });
                            tx.focus(entry_focus_key.clone(), true);
                            tx.instant();
                            true
                        }
                        _ => false,
                    }
                }),
            );
        }
        section = section.child(card);
    }
    section
}


/// U28: the exact-entry row for one insert parameter — same contract as
/// the primary entry row: the field owns focus, Enter commits with exact
/// refusals shown inline, Escape cancels, focus returns to the row either
/// way so keyboard flow never strands.
fn insert_entry_row<S: Host + 'static>(
    state: &State,
    t: Tokens,
    slot: u32,
    _param: usize,
    p: &super::insert::InsertParam,
    row_key: &str,
) -> El {
    let editor = state.editor.as_ref().expect("entry needs a session");
    let entry = editor.entry.as_ref().expect("entry row needs an entry");
    let error = entry.error.clone();
    let row_focus_key = row_key.to_owned();
    let row_focus_key_escape = row_key.to_owned();
    let field = text_input(&editor.entry_edit, NUMBER)
        .key(format!("manifold-insert-entry-{slot}-{}", p.key))
        .label(format!("{} exact value", p.label))
        .single_line()
        .autofocus()
        .max_len(24)
        .h(28.0)
        .grow(1.0)
        .padding(6.0)
        .fill(t.background)
        .border(1.0, t.accent)
        .radius(4.0)
        .color(t.text)
        .caret_color(t.accent)
        .placeholder(
            match p.unit {
                Some(unit) => format!("{}..={} {}", p.min, p.max, unit),
                None => format!("{}..={}", p.min, p.max),
            },
            t.secondary,
        )
        .on_edit(move |s: &mut S| {
            &mut s
                .manifold_mut()
                .editor
                .as_mut()
                .expect("entry editor")
                .entry_edit
        })
        .on_submit(move |s: &mut S, tx| {
            dispatch(s, Action::CommitEntry);
            tx.focus(row_focus_key.clone(), true);
        })
        .on_input_key(move |s: &mut S, event, tx| match event.key {
            Key::Escape => {
                dispatch(s, Action::CancelEntry);
                tx.focus(row_focus_key_escape.clone(), true);
                true
            }
            _ => false,
        });
    let mut rowface = col()
        .key(format!("manifold-insert-entry-row-{slot}-{}", p.key))
        .gap(S1)
        .padding(S2)
        .fill(t.raised)
        .radius(6.0)
        .border(1.0, t.accent)
        .child(
            row()
                .center_y()
                .gap(S2)
                .child(text(p.label).font(LABEL).color(t.text).w(110.0))
                .child(field),
        );
    if let Some(error) = error {
        rowface = rowface.child(text(error).font(CAPTION).color(t.danger));
    }
    rowface
}


// === U26 Euclidean + arp preview with editable commit ====================

/// The rhythm generator section. The Euclidean preview is exact — the
/// pattern rendered is precisely what the effective configuration produces
/// under the shared Bjorklund contract, with musician overrides visible
/// distinctly. The arp surface honestly discloses its input dependency
/// instead of fabricating a preview. Everything stages in the draft;
/// nothing emits until the musician commits explicitly.
fn rhythm_section<S: Host + 'static>(state: &State, t: Tokens) -> El {
    use super::rhythm::{ArpDirection, ArpRate};
    let editor = state.editor.as_ref().expect("rhythm needs a session");
    let rhythm = &editor.rhythm;
    let euclidean = rhythm.euclidean();
    let arp = rhythm.arp();
    let pattern = rhythm.effective_pattern();
    let drafting = rhythm.draft.is_some();

    let mut section = col()
        .key("manifold-rhythm")
        .role("group")
        .label("Rhythm generator")
        .gap(S2);

    // --- Euclidean controls: steps/pulses/rotation steppers with exact
    // readouts. Everything stages; readouts show the effective draft truth.
    let stepper_row = |label: &str, value: String, key: &str, down: super::Action, up: super::Action| {
        let mut r = row()
            .key(format!("manifold-rhythm-{key}"))
            .center_y()
            .gap(S2)
            .child(text(label).font(LABEL).color(t.secondary).w(110.0))
            .child(text(value).font(NUMBER).color(t.accent).w(90.0));
        for (sign, glyph, suffix, action) in [
            ("down", "−", "down", down),
            ("up", "+", "up", up),
        ] {
            let _ = sign;
            let face = row()
                .key(format!("manifold-rhythm-{key}-{suffix}"))
                .role("button")
                .label(format!("{label} {suffix}"))
                .center()
                .h(24.0)
                .w(24.0)
                .radius(4.0)
                .border(1.0, t.stroke)
                .fill(t.raised)
                .child(text(glyph).font(CAPTION).color(t.text));
            r = r.child(
                t.interactive(face)
                    .press_on_return()
                    .on_press(move |s: &mut S| dispatch(s, action.clone())),
            );
        }
        r
    };

    section = section
        .child(stepper_row(
            "Steps",
            format!("{}", euclidean.steps),
            "steps",
            super::Action::StepsEuclidean { delta: -1 },
            super::Action::StepsEuclidean { delta: 1 },
        ))
        .child(stepper_row(
            "Pulses",
            format!("{}", euclidean.pulses),
            "pulses",
            super::Action::PulsesEuclidean { delta: -1 },
            super::Action::PulsesEuclidean { delta: 1 },
        ))
        .child(stepper_row(
            "Rotation",
            format!("{}", euclidean.rotation),
            "rotate",
            super::Action::RotateEuclidean { delta: -1 },
            super::Action::RotateEuclidean { delta: 1 },
        ));

    // --- The exact pattern preview: one keyed cell per step. Active cells
    // accent-filled; forced-on overrides accent-bordered; forced-off shown
    // explicitly. Clicking cycles the override. Cells are buttons because
    // they are the editing surface, not just a display.
    let overrides = rhythm.overrides().to_vec();
    let mut grid_row = row()
        .key("manifold-rhythm-grid")
        .gap(2.0)
        .center_y();
    for (i, active) in pattern.iter().enumerate() {
        let override_state = overrides.get(i).copied().flatten();
        let cell_key = format!("manifold-rhythm-step-{i}");
        let (fill, border) = match (active, override_state) {
            (true, None) => (t.accent.alpha(0.8), t.accent),
            (false, None) => (t.raised, t.stroke),
            (_, Some(true)) => (t.accent.alpha(0.8), t.warning),
            (_, Some(false)) => (t.raised, t.warning),
        };
        let label = match override_state {
            Some(true) => format!("step {} — forced on", i + 1),
            Some(false) => format!("step {} — forced off", i + 1),
            None => format!("step {} — {}", i + 1, if *active { "on" } else { "off" }),
        };
        let face = row()
            .key(cell_key)
            .role("button")
            .label(label)
            .center()
            .h(28.0)
            .w(24.0)
            .radius(3.0)
            .border(1.0, border)
            .fill(fill)
            .child(
                text(if *active { "●" } else { "·" })
                    .font(CAPTION)
                    .color(if *active { t.background } else { t.secondary }),
            );
        grid_row = grid_row.child(
            t.interactive(face)
                .press_on_return()
                .on_press(move |s: &mut S| dispatch(s, super::Action::ToggleRhythmStep { index: i })),
        );
    }
    section = section.child(grid_row);

    // Exact textual truth of the pattern for accessibility — the cells are
    // visual, the text is exact.
    let pattern_text: String = pattern.iter().map(|b| if *b { 'x' } else { '.' }).collect();
    section = section.child(
        text(format!("pattern {pattern_text}"))
            .font(CAPTION)
            .color(t.secondary)
            .key("manifold-rhythm-pattern-text")
            .role("note"),
    );

    // --- Arp surface: rate/direction/octaves with the honest dependency
    // disclosure. No fake preview — the sounding result needs held notes.
    let mut arp_row = row()
        .key("manifold-rhythm-arp")
        .center_y()
        .gap(S2)
        .child(text("Arp").font(LABEL).color(t.secondary).w(110.0));
    for rate in ArpRate::ALL {
        let selected = arp.rate == rate;
        let face = row()
            .key(format!("manifold-rhythm-arp-rate-{}", rate.label().replace('/', "_")))
            .role("button")
            .label(format!("arp rate {}", rate.label()))
            .center()
            .h(24.0)
            .px(S2)
            .radius(4.0)
            .border(1.0, if selected { t.accent } else { t.stroke })
            .fill(if selected { t.accent.alpha(0.25) } else { t.raised })
            .child(text(rate.label()).font(CAPTION).color(t.text));
        arp_row = arp_row.child(
            t.interactive(face)
                .press_on_return()
                .checked(selected)
                .on_press(move |s: &mut S| dispatch(s, super::Action::SetArpRate(rate))),
        );
    }
    section = section.child(arp_row);

    let mut dir_row = row()
        .key("manifold-rhythm-arp-dir")
        .center_y()
        .gap(S2)
        .child(text("Direction").font(LABEL).color(t.secondary).w(110.0));
    for direction in ArpDirection::ALL {
        let selected = arp.direction == direction;
        let face = row()
            .key(format!("manifold-rhythm-arp-dir-{}", direction.label()))
            .role("button")
            .label(format!("arp direction {}", direction.label()))
            .center()
            .h(24.0)
            .px(S2)
            .radius(4.0)
            .border(1.0, if selected { t.accent } else { t.stroke })
            .fill(if selected { t.accent.alpha(0.25) } else { t.raised })
            .child(text(direction.label()).font(CAPTION).color(t.text));
        dir_row = dir_row.child(
            t.interactive(face)
                .press_on_return()
                .checked(selected)
                .on_press(move |s: &mut S| dispatch(s, super::Action::SetArpDirection(direction))),
        );
    }
    section = section.child(dir_row);
    section = section.child(stepper_row(
        "Octaves",
        format!("{}", arp.octaves),
        "octaves",
        super::Action::OctavesArp { delta: -1 },
        super::Action::OctavesArp { delta: 1 },
    ));
    section = section.child(
        text("arp output depends on the notes held — no preview without input")
            .font(CAPTION)
            .color(t.secondary)
            .key("manifold-rhythm-arp-honest")
            .role("note"),
    );

    // --- Commit row: visible only while a draft exists. Commit emits
    // exactly once; cancel restores the committed baseline byte-exactly.
    if drafting {
        section = section.child(
            row()
                .key("manifold-rhythm-draft")
                .center_y()
                .gap(S2)
                .child(
                    text("Staged — not committed")
                        .font(CAPTION)
                        .color(t.warning)
                        .key("manifold-rhythm-staged-note")
                        .role("status"),
                )
                .child(spacer())
                .child(
                    button::<S>(t, "Commit rhythm", true)
                        .key("manifold-rhythm-commit")
                        .on_press(|s: &mut S| dispatch(s, super::Action::CommitRhythm)),
                )
                .child(
                    button::<S>(t, "Cancel", true)
                        .key("manifold-rhythm-cancel")
                        .on_press(|s: &mut S| dispatch(s, super::Action::CancelRhythm)),
                ),
        );
    }
    section
}


// === U27 media warnings + beginner keyboard flow =========================

/// Media collection warning: exact host-certified truth, warning-colored,
/// never fabricated. Rendered only when the host's truth carries a warning.
fn media_warning(t: Tokens, warning: &str) -> El {
    row()
        .key("manifold-media-warning")
        .role("alert")
        .label("Media collection warning")
        .center_y()
        .gap(S2)
        .padding(S2)
        .fill(t.warning.alpha(0.15))
        .border(1.0, t.warning)
        .radius(6.0)
        .child(
            text(warning.to_owned())
                .font(CAPTION)
                .color(t.text)
                .wrap()
                .key("manifold-media-warning-text"),
        )
}

/// The beginner keyboard guide: exact, complete, dismissible. Every hint in
/// it is a key the panel actually honors — verified by the keyboard-only
/// mounted tests, so the guide can never lie to a beginner.
fn beginner_guide<S: Host + 'static>(t: Tokens) -> El {
    col()
        .key("manifold-beginner-guide")
        .role("region")
        .label("Keyboard guide")
        .gap(S1)
        .padding(S2)
        .fill(t.raised)
        .border(1.0, t.stroke)
        .radius(6.0)
        .child(
            text("Keyboard: Page Up/Down moves between controls · arrows step the value · shift+↑/↓ fine-steps · type a number for exact entry · Enter commits · Delete resets · Escape cancels")
                .font(CAPTION)
                .color(t.text)
                .wrap()
                .key("manifold-beginner-hint-editing"),
        )
        .child(
            text("Apply writes the instrument · Cancel restores · [ ] trim the region · rhythm steps click or toggle")
                .font(CAPTION)
                .color(t.secondary)
                .wrap()
                .key("manifold-beginner-hint-commit"),
        )
        .child(
            row()
                .center_y()
                .gap(S2)
                .child(spacer())
                .child(
                    button::<S>(t, "Got it", true)
                        .key("manifold-beginner-dismiss")
                        .on_press(|s: &mut S| dispatch(s, super::Action::DismissBeginnerGuide)),
                ),
        )
}
