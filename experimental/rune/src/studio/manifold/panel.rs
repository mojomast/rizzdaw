//! The `manifold/plucked-string` editor panel: seven descriptor controls
//! with exact numeric entry, presets with favorites, Apply/Cancel/Undo/Redo
//! discipline, dirty-switch protection, stale-draft refusal, inert states
//! and feedback bound only to host-supplied readings. Everything interactive
//! funnels through [`crate::manifold::dispatch`]; the view itself is pure
//! presentation of module state.

use rizzdaw_rune::design::{CAPTION, LABEL, NUMBER, SECTION, Tokens};
use rune::tok::space::{S1, S2, S3, S6};
use rune::{
    Color, Cx, El, Key, Phase, ScrollSpec, Shape, canvas, col, el, row, spacer, text, text_input,
};

use super::descriptor::{self, ControlDescriptor, PARAMS, RowKind};
use super::state::{Action, Health, State};
use super::{Host, dispatch};

/// Panel entry point. `compact` selects the narrow layout (one column,
/// condensed preset rows); the caller derives it from window width so the
/// same contract serves 1920×1080 and compact arrangements.
pub fn view<S: Host + 'static>(s: &S, _cx: &mut Cx<S>, t: Tokens, compact: bool) -> El {
    view_embedded(s, t, compact).scroll(ScrollSpec::default())
}

/// In Notes the page scrolls the toolbar and panel together. A second viewport
/// here would receive focus reveals even when it has no scroll travel.
pub(crate) fn view_embedded<S: Host + 'static>(s: &S, t: Tokens, compact: bool) -> El {
    let state = s.manifold();
    let mut root = col().key("manifold-panel").gap(S3).padding(S6);
    root = root.child(header::<S>(s, state, t));
    if let Some(notice) = &state.notice {
        root = root.child(
            text(notice.clone())
                .font(CAPTION)
                .color(t.danger)
                .key("manifold-notice"),
        );
    }
    let layout = if compact {
        Layout::Narrow
    } else {
        Layout::Full
    };
    panel_body(s, t, root, layout)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Full,
    Narrow,
    Condensed,
}

/// Short, two-column Notes editor. The caller supplies the remaining height
/// below the Notes toolbars and owns the only scroll viewport. Inert sessions
/// keep the normal recovery UI.
pub(crate) fn view_condensed<S: Host + 'static>(s: &S, t: Tokens, height: f32) -> Option<El> {
    let state = s.manifold();
    let editor = state.editor.as_ref()?;
    if !state.instance(editor.instance)?.health.ready() {
        return None;
    }
    // 28 action bar + 2 × 4 gaps + 224 editor + 24 feedback. Extra host
    // readings, guards and errors may extend this natural height.
    let extra = height < 284.0
        || state.notice.is_some()
        || state.pending_instance_switch.is_some()
        || editor.stale
        || editor.pending_switch.is_some()
        || editor.entry.as_ref().is_some_and(|e| e.error.is_some())
        || editor.waveform.is_some()
        || !editor.modulation.is_empty()
        || editor.lanes.values().any(|lane| lane.exists)
        || (state.presets.len() > 5 && state.visible_presets().len() > 5);
    let mut bar = row()
        .key("manifold-editor-bar")
        .sticky_top(0.0)
        .fill(t.background)
        .center_y()
        .gap(S3)
        .child(header(s, state, t).grow(1.0));
    if extra {
        bar = bar.child(
            text("Wheel to scroll · PgUp / PgDn to move")
                .key("manifold-scroll-hint")
                .font(CAPTION)
                .color(t.secondary),
        );
    }
    let mut root = col()
        .key("manifold-panel")
        .gap(S1)
        .child(bar.child(commit_row(s, t).w(if s.has_print_control() { 300.0 } else { 384.0 })));
    if let Some(notice) = &state.notice {
        root = root.child(
            text(notice.clone())
                .font(CAPTION)
                .color(t.danger)
                .wrap()
                .key("manifold-notice"),
        );
    }
    Some(panel_body(s, t, root, Layout::Condensed))
}

fn panel_body<S: Host + 'static>(s: &S, t: Tokens, mut root: El, layout: Layout) -> El {
    let state = s.manifold();
    let condensed = layout == Layout::Condensed;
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
                        let controls = controls_section::<S>(state, t, layout);
                        let side = side_section::<S>(state, t, layout, s.development_fixture());
                        if layout == Layout::Narrow {
                            root = root.child(controls).child(side);
                        } else {
                            root = root.child(
                                row()
                                    .gap(if condensed { S2 } else { S6 })
                                    .child(controls.grow(1.0))
                                    .child(side.w(300.0)),
                            );
                        }
                        if !condensed {
                            root = root.child(commit_row(s, t));
                        }
                        if !condensed || editor.waveform.is_some() {
                            root = root.child(waveform_section::<S>(s, state, t));
                        }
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
    let mut head = row()
        .center_y()
        .gap(S2)
        .child(text("Plucked String").font(SECTION).color(t.text));
    if fixture {
        head = head.child(
            text("DEVELOPMENT FIXTURE")
                .font(CAPTION)
                .color(t.background)
                .px(S2)
                .py(S1)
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
        for (slot, value) in editor.draft.iter().enumerate() {
            list = list.child(control_row_static(t, slot, *value, true));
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
                .on_press(|s: &mut S| dispatch(s, Action::ReloadStale)),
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
        .on_mount(|_: &mut S, tx| tx.focus("manifold-btn-Keep editing", true))
        .on_key_preview(|s: &mut S, ev, tx| {
            if ev.key != Key::Escape {
                return false;
            }
            dispatch(s, Action::DeclineSwitch);
            tx.focus("manifold-preset-search", true);
            true
        })
        .center_y()
        .gap(S3)
        .padding(S3)
        .fill(t.panel)
        .border(1.0, t.warning)
        .radius(6.0)
        .child(
            text(format!("Loading \"{name}\" discards your unsaved edits."))
                .font(CAPTION)
                .color(t.text)
                .wrap(),
        )
        .child(spacer())
        .child(
            button::<S>(t, "Discard edits", true).on_press(|s: &mut S, tx: &mut rune::Tx| {
                dispatch(s, Action::ConfirmSwitch);
                tx.focus("manifold-preset-search", true);
            }),
        )
        .child(
            button::<S>(t, "Keep editing", true).on_press(|s: &mut S, tx: &mut rune::Tx| {
                dispatch(s, Action::DeclineSwitch);
                tx.focus("manifold-preset-search", true);
            }),
        )
}

// Presentation only: keep the same descriptor traversal and roving focus
// group when switching density, including when a slider becomes an input.
fn control_group(key: &str) -> (&'static str, &'static str) {
    match key {
        "decay" | "brightness" => ("manifold-group-tone", "Tone"),
        "pickPosition" | "stiffness" | "bowPressure" => ("manifold-group-string", "String"),
        "stereoWidth" | "level" => ("manifold-group-output", "Output"),
        _ => ("manifold-group-other", "Other"),
    }
}

fn controls_section<S: Host + 'static>(state: &State, t: Tokens, layout: Layout) -> El {
    let editor = state.editor.as_ref().expect("controls need a session");
    let condensed = layout == Layout::Condensed;
    // The reusable descriptor contract: presentation derives from the runtime
    // descriptor set, never from panel position. The plucked-string fixture's
    // certified set is fully known; should a host ever supply one that is
    // not, rows degrade exactly per the lab fallback rules instead of
    // fabricating mutation paths.
    let set = descriptor::plucked_string_set();
    let set_valid = descriptor::validate_set(&set).is_ok();
    let mut list = col()
        .key("manifold-controls")
        .role("group")
        .label("Plucked String controls")
        .gap(if layout == Layout::Full { S2 } else { S1 })
        .focus_group();
    let draw_map = if condensed {
        string_map::condensed
    } else {
        string_map::view
    };
    if set_valid && let Some(map) = draw_map(&editor.draft, t) {
        list = list.child(map);
    }
    if !editor.modulation.is_empty() && !editor.modulation_connected {
        // Disconnected: frozen readings must not pass as live. Show the
        // state once, honestly.
        list = list.child(
            text("Modulation disconnected · showing base values")
                .font(CAPTION)
                .color(t.warning)
                .wrap()
                .key("manifold-modulation-disconnected")
                .role("status"),
        );
    }
    let control_at = |slot: usize| {
        let control = &set[slot];
        let entering = editor.entry.is_some() && editor.cursor == slot;
        if !set_valid || descriptor::row_kind(control) == RowKind::InertText {
            // Invalid or unknown-metadata controls are inspection-only text
            // in key order — no mutation path exists for them.
            control_row_static(t, slot, editor.draft[slot], true)
        } else if entering {
            let entry = entry_row::<S>(state, t, slot);
            if condensed { entry.py(S1) } else { entry }
        } else {
            let slider = control_row::<S>(state, t, slot, control, layout);
            if condensed { slider.py(S1) } else { slider }
        }
    };
    if layout == Layout::Narrow {
        for slot in 0..PARAMS.len() {
            list = list.child(control_at(slot));
        }
        return list;
    }

    // Put headings beside the controls so fitting the panel costs no extra
    // height. Bow pressure spans the second String row for its capability note.
    let mut slots = 0..PARAMS.len();
    for group in PARAMS.chunk_by(|a, b| control_group(a.key) == control_group(b.key)) {
        let (key, label) = control_group(group[0].key);
        let mut rows = col().gap(S1);
        for pair in group.chunks(2) {
            let mut line = row().gap(S1);
            for slot in slots.by_ref().take(pair.len()) {
                line = line.child(control_at(slot).grow(1.0));
            }
            rows = rows.child(line);
        }
        list = list.child(
            row()
                .key(key)
                .role("group")
                .label(label)
                .fill(t.panel)
                .radius(6.0)
                .gap(S1)
                .child(
                    row()
                        .w(if condensed { 68.0 } else { 84.0 })
                        .center()
                        .fill(t.raised)
                        .radius(6.0)
                        .a11y_hidden()
                        .child(
                            text(label)
                                .font(if condensed { LABEL } else { SECTION })
                                .color(t.accent),
                        ),
                )
                .child(rows.grow(1.0)),
        );
    }
    list
}

#[path = "string_map.rs"]
mod string_map;

/// The interaction contract for one descriptor row: click or arrows step,
/// shift-arrows fine-step, drag positions, double-click or Delete resets,
/// Enter or a printable character opens exact entry. The row's accessible
/// value is the exact physical readout.
fn control_row<S: Host + 'static>(
    state: &State,
    t: Tokens,
    slot: usize,
    control: &ControlDescriptor,
    layout: Layout,
) -> El {
    let editor = state.editor.as_ref().expect("row needs a session");
    let p = &PARAMS[slot];
    let value = editor.draft[slot];
    let readout = control.readout(value);
    let fraction = control.fraction(value);
    let selected = editor.cursor == slot;
    let previous = state
        .instance(editor.instance)
        .filter(|_| !editor.stale && !editor.descriptor_mismatch)
        .map(|i| i.applied[slot])
        .filter(|&applied| applied != value);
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
    let title = row()
        .center_y()
        .gap(S2)
        .child(text(p.label).font(LABEL).color(t.text));
    let mut hint = spacer();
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
            Some(text_note)
        }
        _ if super::state::automatable_first(p.key) => {
            hint = text("Automatable")
                .grow(1.0)
                .truncate()
                .help_when_truncated("Automatable")
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("manifold-lane-{}", p.key));
            None
        }
        _ => None,
    };
    // Draft capability only: the host owns the selected attack.
    if p.key == "bowPressure" {
        hint = text(if value == 0.0 {
            "Pluck only · bowed notes silent"
        } else {
            "Hybrid · pluck and bow available"
        })
        .key("manifold-articulation")
        .role("note")
        .font(CAPTION)
        .color(t.secondary)
        .grow(1.0)
        .wrap();
    }
    let number = if layout == Layout::Full {
        SECTION.mono()
    } else {
        NUMBER
    };
    let edge = if selected {
        t.accent
    } else if layout == Layout::Narrow {
        t.stroke
    } else {
        t.panel
    };
    let title = title.child(hint).child(
        text(readout.clone())
            .key(format!("manifold-value-{}", p.key))
            .font(number)
            .color(if previous.is_some() {
                t.warning
            } else {
                t.text
            }),
    );
    let comparison = previous
        .map(|v| format!(" Applied value: {}.", control.readout(v)))
        .unwrap_or_default();
    let face = col()
        .key(key)
        .role("slider")
        .label(p.label)
        .a11y_value(readout)
        .range_value(value as f64, p.min as f64, p.max as f64)
        .range_step(p.step as f64)
        .help(format!(
            "{}{comparison} Arrows step, Shift+arrows fine step, drag positions. Enter types an exact value; Delete or double-click resets to {}.",
            p.help,
            p.readout(p.default),
        ))
        .gap(S1)
        .px(S3)
        .py(S2)
        .fill(if selected { t.raised } else { t.panel })
        .radius(6.0)
        .border(1.0, edge)
        .child(title)
        .child(track(t, fraction));
    let face = if let Some(note) = lane_note {
        face.child(
            text(note)
                .font(CAPTION)
                .color(t.accent)
                .wrap()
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
                .wrap()
                .key(format!("manifold-mod-{}", p.key))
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
                    tx.focus(format!("manifold-entry-{}", PARAMS[slot].key), true);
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
                    tx.focus(format!("manifold-entry-{}", PARAMS[slot].key), true);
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
        let key = format!("manifold-param-{}", PARAMS[editor.cursor].key);
        tx.scroll_into_view(key.clone());
        tx.focus(key, true);
    }
}

/// Inert presentation of one control: exact value visible, every mutation
/// path disabled.
fn control_row_static(t: Tokens, slot: usize, value: f32, disabled: bool) -> El {
    let p = &PARAMS[slot];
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

/// The exact-entry row replaces the slider while typing: the field owns
/// focus, Enter commits (exact refusal shows inline), Escape cancels.
fn entry_row<S: Host + 'static>(state: &State, t: Tokens, slot: usize) -> El {
    let editor = state.editor.as_ref().expect("entry needs a session");
    let p = &PARAMS[slot];
    let entry = editor.entry.as_ref().expect("entry row needs an entry");
    let instance = editor.instance;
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
        .on_focus_lost(move |s: &mut S, _tx| {
            // A retained blur for a replaced slider must not cancel another
            // control's new entry. A rejected submission stays unresolved
            // (and blocks Print) until corrected or explicitly dismissed.
            if s.manifold().editor.as_ref().is_some_and(|ed| {
                ed.instance == instance
                    && ed.cursor == slot
                    && ed.entry.as_ref().is_some_and(|entry| entry.error.is_none())
            }) {
                dispatch(s, Action::CancelEntry);
            }
        })
        .on_submit(move |s: &mut S, tx| {
            dispatch(s, Action::CommitEntry);
            if s.manifold()
                .editor
                .as_ref()
                .is_some_and(|ed| ed.entry.is_none())
            {
                tx.focus_when_shown(format!("manifold-param-{}", p.key), true);
            }
        })
        .on_input_key(move |s: &mut S, event, tx| match event.key {
            Key::Escape => {
                dispatch(s, Action::CancelEntry);
                tx.focus_when_shown(format!("manifold-param-{}", p.key), true);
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
        rowface = rowface.child(text(error).font(CAPTION).color(t.danger).wrap());
    }
    rowface
}

/// Divide the available travel around the thumb. At either endpoint one
/// segment disappears completely, including at zero bow pressure.
fn track(t: Tokens, fraction: f32) -> El {
    let f = fraction.clamp(0.0, 1.0);
    let mut rail = row().h(12.0).center_y().a11y_hidden();
    if f > 0.0 {
        rail = rail.child(el().h(S1).grow(f).fill(t.accent).radius(2.0));
    }
    rail = rail.child(el().size(S2, S3).fill(t.text).radius(3.0));
    if f < 1.0 {
        rail = rail.child(el().h(S1).grow(1.0 - f).fill(t.stroke).radius(2.0));
    }
    rail
}

fn commit_row<S: Host + 'static>(s: &S, t: Tokens) -> El {
    let state = s.manifold();
    let editor = state.editor.as_ref().expect("commit row needs a session");
    let instance = state.instance(editor.instance);
    let dirty = instance.map(|i| editor.dirty(i)).unwrap_or(false);
    let stale = editor.stale;
    let history_ready = !stale && instance.is_some_and(|i| !editor.editing(i));
    let can_undo = history_ready && !editor.undo.is_empty();
    let can_redo = history_ready && !editor.redo.is_empty();
    let mut actions = row()
        .key("manifold-commit")
        .center_y()
        .gap(S2)
        .child({
            let b =
                button::<S>(t, "Apply", dirty && !stale).help("Commit the draft to the instrument");
            if dirty && !stale {
                b.on_press(|s: &mut S| dispatch(s, Action::Apply))
            } else {
                b
            }
        })
        .child({
            let b =
                button::<S>(t, "Cancel", dirty).help("Discard the draft; nothing was written yet");
            if dirty {
                b.on_press(|s: &mut S| dispatch(s, Action::Cancel))
            } else {
                b
            }
        });
    if !s.has_print_control() {
        let print = state.print_status();
        actions = actions.child(match print {
            Ok(record) => {
                let instance = record.id;
                let revision = record.revision;
                button::<S>(t, "Print", true)
                    .help("Print the applied instrument to audio")
                    .on_press(move |s: &mut S| {
                        dispatch(s, Action::RequestPrint { instance, revision })
                    })
            }
            Err(reason) => {
                button::<S>(t, "Print", false).help(format!("Print unavailable: {reason}"))
            }
        });
    }
    actions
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

fn side_section<S: Host + 'static>(state: &State, t: Tokens, layout: Layout, fixture: bool) -> El {
    let condensed = layout == Layout::Condensed;
    let editor = state.editor.as_ref().expect("side needs a session");
    let instance = state.instance(editor.instance);
    let dirty = instance.map(|i| editor.dirty(i)).unwrap_or(false);
    let visible = state.visible_presets();
    let mut list = col()
        .key("manifold-presets")
        .role("listbox")
        .label(if fixture {
            "Presets — development fixture content"
        } else {
            "Presets"
        })
        .gap(if layout == Layout::Full { S2 } else { S1 })
        .padding(if condensed { S2 } else { S3 })
        .fill(t.panel)
        .border(1.0, t.stroke)
        .radius(8.0)
        .child({
            let mut title = row().center_y().child(
                text("Presets")
                    .font(if condensed { LABEL } else { SECTION })
                    .color(t.text),
            );
            if dirty && condensed {
                title = title.child(spacer()).child(
                    text("Confirm before switching")
                        .font(CAPTION)
                        .color(t.secondary),
                );
            }
            title
        });

    // Unified search + favorites filter: one surface, both compose. Search
    // text edits directly into module state; Up/Down walk the visible list
    // and Enter chooses the highlight (with dirty protection intact).
    let search = text_input(&state.preset_search, CAPTION)
        .key("manifold-preset-search")
        .label("Search presets")
        .single_line()
        .max_len(64)
        .h(28.0)
        .grow(1.0)
        .padding(S1)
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
            .h(28.0)
            .px(S2)
            .radius(4.0)
            .border(1.0, if fav_active { t.accent } else { t.stroke })
            .fill(if fav_active { t.raised } else { t.panel })
            .child(
                text(if fav_active {
                    "★ Favorites"
                } else {
                    "☆ All"
                })
                .font(CAPTION)
                .color(if fav_active { t.accent } else { t.secondary }),
            );
        t.interactive(face)
            .press_on_return()
            .checked(fav_active)
            .help("Restrict the list to starred presets")
            .on_press(|s: &mut S| dispatch(s, Action::ToggleFavoritesOnly))
    };
    let mut filters = row().center_y().gap(S1).child(search);
    if !state.preset_search.text.is_empty() {
        filters = filters.child(
            button::<S>(t, "Clear", true)
                .label("Clear preset search")
                .on_press(|s: &mut S, tx: &mut rune::Tx| {
                    dispatch(s, Action::ClearSearch);
                    tx.focus("manifold-preset-search", true);
                }),
        );
    }
    list = list.child(filters.child(fav_toggle));

    if visible.is_empty() {
        list = list.child(
            text("No presets match.")
                .font(CAPTION)
                .color(t.secondary)
                .px(S1)
                .py(S1),
        );
    }
    for (position, (real, preset)) in visible.iter().enumerate() {
        let real = *real;
        let starred = preset.favorite;
        let highlighted = position == state.list_cursor;
        // Browsing with the keyboard moves the highlight without loading a
        // sound. Compare all seven values, independent of the search cursor.
        let matching = if editor.stale || editor.descriptor_mismatch {
            None
        } else if instance.is_some_and(|i| i.applied == preset.values) {
            Some(("Applied", ", matches applied settings", t.accent))
        } else if editor.draft == preset.values {
            Some(("Draft", ", matches draft settings", t.warning))
        } else {
            None
        };
        let mut rowface = row()
            .key(format!("manifold-preset-{real}"))
            .role("option")
            .label(format!(
                "{}{}{}",
                preset.name,
                if starred { ", favorite" } else { "" },
                matching.map_or("", |(_, description, _)| description)
            ))
            .center_y()
            .gap(S2)
            .px(S2)
            .py(if condensed { S1 } else { S2 })
            .min_h(28.0)
            .fill(if highlighted { t.raised } else { t.background })
            .radius(6.0)
            .border(1.0, if highlighted { t.accent } else { t.stroke })
            .child(
                text(if starred { "★" } else { "☆" })
                    .font(LABEL)
                    .color(if starred { t.accent } else { t.secondary }),
            )
            .child(
                text(preset.name.clone())
                    .font(LABEL)
                    .color(t.text)
                    .grow(1.0)
                    .truncate()
                    .help_when_truncated(preset.name.clone()),
            );
        if let Some((status, _, color)) = matching {
            rowface = rowface.child(
                text(status)
                    .key(format!("manifold-match-{real}"))
                    .font(CAPTION)
                    .color(color)
                    .a11y_hidden(),
            );
        }
        let rowface =
            t.interactive(rowface)
                .focus_selected(highlighted)
                .on_press(move |s: &mut S| {
                    dispatch(s, Action::SelectPreset(real));
                });
        let star_label: &'static str = if starred { "Unstar" } else { "Star" };
        let star = {
            let face = row()
                .key(format!("manifold-star-{real}"))
                .role("button")
                .label(format!("{star_label} {}", preset.name))
                .center()
                .h(if condensed { 28.0 } else { 32.0 })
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
        list = list.child(
            row()
                .center_y()
                .gap(S1)
                .child(rowface.grow(1.0))
                .child(star),
        );
    }
    if dirty && !condensed {
        list = list.child(
            text("Choosing a preset while edited asks before discarding.")
                .font(CAPTION)
                .color(t.secondary)
                .wrap(),
        );
    }
    list
}

/// Keep the host's actual measurements prominent even on a partial feed.
/// Missing data shares one secondary line; explanations live in help.
fn feedback_strip(state: &State, t: Tokens) -> El {
    let editor = state.editor.as_ref().expect("feedback needs a session");
    let feedback = editor.feedback.unwrap_or_default();
    let reading = |key: &'static str, label: String, color: Color| {
        text(label).key(key).font(NUMBER).color(color)
    };
    let mut strip = row()
        .key("manifold-feedback")
        .role("group")
        .label("Instrument feedback")
        .center_y()
        .gap(S3)
        .px(S2)
        .py(S1);
    if let Some(db) = feedback.level_dbfs {
        strip = strip.child(reading(
            "manifold-feedback-peak",
            format!("Peak {db:.1} dBFS"),
            t.accent,
        ));
    }
    if let Some(voices) = feedback.voices {
        let unit = if voices == 1 { "voice" } else { "voices" };
        strip = strip.child(reading(
            "manifold-feedback-voices",
            format!("{voices} {unit}"),
            t.text,
        ));
    }
    if feedback.level_dbfs.is_none() && feedback.voices.is_none() {
        strip = strip.child(
            text("Live readings unavailable")
                .key("manifold-feedback-empty")
                .font(CAPTION)
                .color(t.secondary)
                .help("The host has supplied neither a peak level nor a voice count."),
        );
    }
    if editor.waveform.is_none() {
        strip = strip.child(
            text("Waveform unavailable")
                .key("manifold-waveform-empty")
                .role("note")
                .label("No waveform data supplied")
                .font(CAPTION)
                .color(t.secondary)
                .help("Region navigation requires waveform data from the host."),
        );
    }
    strip
}

fn button<S: Host + 'static>(t: Tokens, label: &'static str, enabled: bool) -> El {
    let (fill, ink, border) = match (enabled, label) {
        (true, "Apply") => (t.accent, t.background, t.accent),
        (true, _) => (t.raised, t.text, t.stroke),
        (false, _) => (t.panel, t.secondary, t.panel),
    };
    let face = row()
        .key(format!("manifold-btn-{label}"))
        .role("button")
        .label(label)
        .center()
        .h(28.0)
        .px(S3)
        .radius(5.0)
        .border(1.0, border)
        .fill(fill)
        .child(text(label).font(LABEL).color(ink));
    if enabled {
        t.interactive(face).press_on_return()
    } else {
        face.disabled(true)
    }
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
        // The feedback strip owns the empty state.
        return el().h(0.0).a11y_hidden();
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
    // Region overlay, positioned by true sample coordinates.
    let rx = wave.region.0.saturating_sub(vs) as f32 / span * width;
    let rw = (wave.region.1 - wave.region.0) as f32 / span * width;
    shape = shape.rect(
        [rx.max(0.0), 0.0, rw.min(width), height],
        t.accent.alpha(0.18),
    );

    let readout = format!(
        "region {}..={} of {} samples · view {}..={}",
        wave.region.0, wave.region.1, wave.sample_count, wave.view.0, wave.view.1,
    );
    let nudge = span as i64 / 100;
    let nudge = nudge.max(1);

    col()
        .key("manifold-waveform")
        .role("group")
        .label(if s.development_fixture() {
            "Waveform region navigation — development fixture data"
        } else {
            "Waveform region navigation"
        })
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
            .color(if s.development_fixture() {
                t.warning
            } else {
                t.secondary
            }),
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
                Key::Text(ref t) if t == "[" => Some(NudgeRegion {
                    edge_start: true,
                    delta: nudge,
                }),
                Key::Text(ref t) if t == "{" => Some(NudgeRegion {
                    edge_start: true,
                    delta: -nudge,
                }),
                Key::Text(ref t) if t == "]" => Some(NudgeRegion {
                    edge_start: false,
                    delta: -nudge,
                }),
                Key::Text(ref t) if t == "}" => Some(NudgeRegion {
                    edge_start: false,
                    delta: nudge,
                }),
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
                .on_press(|s: &mut S| dispatch(s, Action::ResolveInstanceSwitch { keep: true })),
        )
        .child(
            button::<S>(t, "Discard draft", true)
                .on_press(|s: &mut S| dispatch(s, Action::ResolveInstanceSwitch { keep: false })),
        )
}

#[cfg(test)]
mod tests {
    use super::super::state::{Feedback, InstanceId, reduce};
    use super::*;
    use rizzdaw_rune::design::Direction;
    use rune::{Env, Runtime};

    struct Notes(State);
    impl Host for Notes {
        fn manifold(&self) -> &State {
            &self.0
        }
        fn manifold_mut(&mut self) -> &mut State {
            &mut self.0
        }
        fn development_fixture(&self) -> bool {
            false
        }
        fn has_print_control(&self) -> bool {
            true
        }
    }

    #[test]
    fn grouped_controls_keep_keyboard_order_in_both_densities() {
        for size in [(996.0, 303.0), (1412.0, 627.0)] {
            let mut state = State::fixture();
            reduce(&mut state, Action::OpenEditor(InstanceId(1))).unwrap();
            let mut rt = Runtime::new(
                Notes(state),
                |s, cx| {
                    let t = Direction::Precision.tokens();
                    let height = cx.window_size().1;
                    if height <= 303.0 {
                        view_condensed(s, t, height).unwrap()
                    } else {
                        view_embedded(s, t, false)
                    }
                },
                size,
                Env::new(true, 1.0),
            );
            rt.frame(0.0);
            rt.update(|_, tx| tx.focus("manifold-param-decay", true));
            rt.frame(0.016);
            for param in PARAMS.iter().skip(1) {
                let event = rune::KeyEvent::from(Key::PageDown);
                rt.key(event.clone());
                rt.key_up(event);
                rt.frame(0.016);
                rt.settle_all();
                let key = format!("manifold-param-{}", param.key);
                assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
            }
        }
    }

    #[test]
    fn condensed_notes_fits_seven_controls_and_five_presets_before_and_after_edit() {
        let mut state = State::fixture();
        let mut fifth = state.presets[0].clone();
        fifth.name = "Fifth".into();
        fifth.key = "test/fifth".into();
        state.presets.push(fifth);
        reduce(&mut state, Action::OpenEditor(InstanceId(1))).unwrap();
        // The surrounding Notes page owns scrolling; the panel gets the
        // remaining 303 points below its three toolbar rows.
        let mut rt = Runtime::new(
            Notes(state),
            |s, _| {
                col()
                    .size(996.0, 425.0)
                    .scroll(ScrollSpec::default())
                    .child(el().h(122.0))
                    .child(view_condensed(s, Direction::Precision.tokens(), 303.0).unwrap())
            },
            (996.0, 425.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        for dirty in [false, true] {
            if dirty {
                rt.click("manifold-preset-1");
                rt.frame(0.016);
            }
            rt.settle_all();
            let elements = rt.elements();
            let visible = |key: &str| {
                let e = elements
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key}"));
                assert!(e.visible[2] >= e.rect[2] - 0.5, "{key}");
                assert!(e.visible[3] >= e.rect[3] - 0.5, "{key}");
                e
            };
            assert!(visible("manifold-panel").rect[3] <= 303.0);
            assert!(visible("manifold-string-map").rect[3] <= 48.0);
            for (group, slots) in [
                ("manifold-group-tone", 0..2),
                ("manifold-group-string", 2..5),
                ("manifold-group-output", 5..7),
            ] {
                let [x, y, w, h] = visible(group).rect;
                for param in &PARAMS[slots] {
                    let [left, top, width, height] =
                        visible(&format!("manifold-param-{}", param.key)).rect;
                    assert!(width >= 100.0 && height >= 40.0);
                    assert!(left > x && left + width <= x + w + 0.5);
                    assert!(top >= y && top + height <= y + h + 0.5);
                    visible(&format!("manifold-value-{}", param.key));
                }
            }
            assert_eq!(visible("manifold-match-0").text.as_deref(), Some("Applied"));
            if dirty {
                assert_eq!(visible("manifold-match-1").text.as_deref(), Some("Draft"));
                assert_eq!(
                    visible("manifold-value-decay").text.as_deref(),
                    Some("12.00 s")
                );
            } else {
                assert!(rt.find("manifold-match-1").is_none());
            }
            for i in 0..5 {
                assert!(visible(&format!("manifold-preset-{i}")).rect[3] >= 28.0);
                assert!(visible(&format!("manifold-star-{i}")).rect[3] >= 28.0);
            }
            for key in ["manifold-btn-Apply", "manifold-btn-Cancel"] {
                assert_eq!(visible(key).disabled, !dirty);
            }
        }
    }

    #[test]
    fn draft_diagram_and_host_feedback_are_independent() {
        let mut state = State::fixture();
        let instance = InstanceId(1);
        reduce(&mut state, Action::OpenEditor(instance)).unwrap();
        let mut rt = Runtime::new(
            state,
            |s, _| {
                let t = Direction::Precision.tokens();
                let draft = &s.editor.as_ref().unwrap().draft;
                col()
                    .child(string_map::view(draft, t).unwrap())
                    .child(feedback_strip(s, t))
            },
            (480.0, 240.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("manifold-string-diagram").is_some());
        assert!(rt.find("manifold-decay-ruler").is_some());
        assert!(rt.find("manifold-waveform-empty").is_some());
        assert!(rt.find("manifold-feedback-empty").is_some());
        rt.update(|s, _| {
            reduce(
                s,
                Action::SetExact {
                    param: descriptor::position("pickPosition").unwrap(),
                    value: 0.67,
                },
            )
            .unwrap();
            reduce(
                s,
                Action::SupplyFeedback {
                    instance,
                    feedback: Feedback {
                        voices: Some(0),
                        ..Feedback::default()
                    },
                },
            )
            .unwrap();
        });
        rt.frame(0.016);
        assert!(rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("manifold-string-map")
                && e.label.as_ref().is_some_and(|s| s.contains("0.67"))
        }));
        assert!(rt.find("manifold-feedback-empty").is_none());
        assert!(rt.find("manifold-feedback-peak").is_none());
        assert!(rt.find("manifold-feedback-voices").is_some());
        assert!(rt.find("manifold-waveform-empty").is_some());
    }
}
