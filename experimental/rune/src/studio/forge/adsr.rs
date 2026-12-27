//! Cohesive ADSR envelope section: the shared host-neutral contract rendered
//! with Rune chrome. Status copy, focus order, preview geometry, samples and
//! drag transactions come from `rizz_vm::forge::envelope`; layout flow, pixels,
//! input routing and scrolling stay host-owned here.
use super::super::{Studio, fx};
use super::controls::{Cursor, tile};
use super::dock::Dock;
use super::edit;
use rizz_dsp::forge::params::{DESCRIPTORS, Descriptor};
use rizz_vm::forge::control::ROTARY_CONTROL_FLOW_SPACING;
use rizz_vm::forge::envelope::{
    ENVELOPE_ADSR_COMPACT_WIDTH, ENVELOPE_ADSR_CURVE_SPACING, ENVELOPE_ADSR_SPACING,
    EnvelopeAdsrScalarView, EnvelopeDrag, EnvelopeHandle, EnvelopeRouteRole,
    envelope_adsr_required_height, envelope_adsr_view, envelope_target_selection_view,
    reset_envelope,
};
use rizz_vm::forge::{Draft, Target};
use rizzdaw_rune::design::{CAPTION, LABEL, Tokens};
use rune::{El, Phase, Shape, canvas, col, el, row, text};

#[cfg(all(test, feature = "workspace-experimental"))]
#[path = "adsr/readout_tests.rs"]
mod readout_tests;

/// Deep-editor group indexes 5..=7 are envelopes 1..=3, matching the
/// canonical section ordering the pager already uses.
pub(super) fn envelope_number(section: usize) -> Option<usize> {
    (5..=7).contains(&section).then(|| section - 4)
}

/// Host chrome the cohesive envelope section adds around the canonical
/// frame: the target selector row, the routes status line and one row per
/// modulation target assigned to the inspected envelope.
fn host_chrome_height(draft: &Draft, n: usize) -> f32 {
    let routes =
        draft.routes_from(&format!("env{n}")).len() + draft.routes_via(&format!("env{n}")).len();
    // selector row + gap, routes status + one row per assignment + trailing gap
    28. + 6. + 16. + (routes as f32) * 16. + 6.
}

// A wide, shallow Compose pane has room for a graph beside the knobs.
// Ask the VM for a compact graph at its actual paint width for hit testing.
const COLUMN_GAP: f32 = 16.;
const RESET_HEIGHT: f32 = 30.; // fx::button is taller than the VM choice lane.
// Two CAPTION lines, including the long restart explanation.
const HINT_HEIGHT: f32 = 32.;
fn side_width(s: &Studio, width: f32) -> Option<f32> {
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::mounted(s, crate::workspace::Panel::Forge)
        && !crate::workspace::maximized(s)
        && width >= 800.
    {
        return Some((width - COLUMN_GAP - 464.).min(ENVELOPE_ADSR_COMPACT_WIDTH - 1.));
    }
    let _ = (s, width);
    None
}

/// Section only: the host adds the navigation row once, above this frame.
pub(super) fn required_height(s: &Studio, draft: &Draft, n: usize, width: f32) -> f32 {
    if side_width(s, width).is_some() {
        use rizz_vm::forge::control::ROTARY_CONTROL_COMPACT_SIZE;
        use rizz_vm::forge::envelope::{
            ENVELOPE_ADSR_COMPACT_PREVIEW_HEIGHT, ENVELOPE_ADSR_RETRIGGER_HEIGHT,
            ENVELOPE_ADSR_STATUS_HEIGHT, ENVELOPE_ADSR_TITLE_HEIGHT,
        };
        let graph = host_chrome_height(draft, n)
            + ENVELOPE_ADSR_TITLE_HEIGHT
            + ENVELOPE_ADSR_COMPACT_PREVIEW_HEIGHT
            + ENVELOPE_ADSR_STATUS_HEIGHT
            + 2. * ENVELOPE_ADSR_SPACING;
        let controls = 2. * ROTARY_CONTROL_COMPACT_SIZE.height
            + ENVELOPE_ADSR_RETRIGGER_HEIGHT.max(RESET_HEIGHT)
            + HINT_HEIGHT
            + 3. * ENVELOPE_ADSR_SPACING;
        return graph.max(controls);
    }
    envelope_adsr_required_height(width < ENVELOPE_ADSR_COMPACT_WIDTH)
        + host_chrome_height(draft, n)
        + 2. * ENVELOPE_ADSR_SPACING
}

fn descriptor(key: &str) -> Option<&'static Descriptor> {
    DESCRIPTORS.iter().find(|d| d.key == key)
}

/// Drag geometry for one junction: screen position plus the physical-unit
/// scales shared by every handle on the strip.
#[derive(Clone, Copy)]
struct HandleGeom {
    cx: f32,
    cy: f32,
    width: f32,
    strip_h: f32,
    total_s: f32,
}

/// One direct-manipulation junction. Handles are pointer affordances only:
/// the shared contract keeps them out of the keyboard order because every
/// mutation they perform is duplicated by a precise editable scalar lane.
fn handle(target: Target, which: EnvelopeHandle, n: usize, geom: HandleGeom, t: Tokens) -> El {
    let HandleGeom {
        cx,
        cy,
        width,
        strip_h,
        total_s,
    } = geom;
    let caption = which.accessibility_caption();
    let dot = el().size(9., 9.).radius(4.5).fill(t.text).child(
        el().size(5., 5.)
            .radius(2.5)
            .fill(t.accent)
            .absolute(2., 2.),
    );
    el().key(format!("forge-adsr-handle-{}", caption.replace(' ', "-")))
        .label(format!("Drag {}", caption))
        .help(match which {
            EnvelopeHandle::AttackEnd => "Drag right for a slower attack. Escape cancels.",
            EnvelopeHandle::DecayEnd => {
                "Drag right for a longer decay, up for more sustain. Escape cancels."
            }
            EnvelopeHandle::ReleaseStart => "Drag left for a longer release. Escape cancels.",
        })
        .size(18., 18.)
        .absolute(cx - 9., cy - 9.)
        .radius(9.)
        .hover_fill(t.accent.alpha(0.3))
        .center()
        .cursor(rune::Cursor::Grab)
        .child(dot.a11y_hidden())
        .on_drag(move |s: &mut Studio, d, tx| {
            if d.phase == Phase::Down {
                if super::control_edit_active(s) || s.forge.picker.is_some() {
                    return;
                }
                let Some(drag) = s
                    .forge
                    .editor
                    .as_ref()
                    .filter(|e| e.writable(s, target) && !e.compare.comparing())
                    .and_then(|e| EnvelopeDrag::begin(&e.draft, which, n))
                else {
                    return;
                };
                // Rune delivers cumulative travel. Freeze both scales at press,
                // even as the preview rescales itself around a longer attack.
                if let Some(e) = &mut s.forge.editor {
                    let direction = if which == EnvelopeHandle::ReleaseStart {
                        -1.
                    } else {
                        1.
                    };
                    e.viz_grab = [direction * total_s / width, -1. / strip_h];
                    s.forge.controls.env_drag = Some(drag);
                }
                return;
            }
            let Some(mut drag) = s.forge.controls.env_drag.take() else {
                return;
            };
            let Some(e) = &s.forge.editor else { return };
            let [time, level] = e.viz_grab;
            let seconds = d.dx * time;
            let amplitude = d.dy * level;
            tx.instant();
            // Up can be the only sample at the final position. A cancelled
            // gesture restores the exact wires, including omitted defaults.
            if d.cancelled() || !seconds.is_finite() || !amplitude.is_finite() {
                edit(s, target, |draft| drag.cancel(draft).map(|_| ()));
            } else if d.phase == Phase::Up {
                edit(s, target, |draft| {
                    drag.change(draft, seconds.into(), amplitude.into())?;
                    drag.commit(draft).map(|_| ())
                });
            } else {
                edit(s, target, |draft| {
                    drag.change(draft, seconds.into(), amplitude.into())
                        .map(|_| ())
                });
                if s.notice.is_empty() {
                    s.forge.controls.env_drag = Some(drag);
                }
            }
        })
}

/// The canonical preview plus its direct-manipulation landmarks, with the
/// sustain hold region shaded so the cycle reads as gate-on, hold, gate-off
/// rather than a bare line.
pub(super) fn preview_strip(
    view: &rizz_vm::forge::envelope::EnvelopeAdsrPreviewView,
    target: Target,
    n: usize,
    t: Tokens,
    width: f32,
    enabled: bool,
) -> El {
    let height = view.bounds.height;
    // Leave room for the full hit target even at zero attack or unity gain.
    let w = width - 18.;
    let h = height - 18.;
    let x = |time: f32| 9. + time * w;
    let y = |level: f32| 9. + (1. - level.clamp(0., 1.)) * h;
    let mut shape = Shape::new().rect([0., 0., width, height], t.background);
    for level in [0., 0.25, 0.5, 0.75, 1.] {
        shape = shape.rect([9., y(level) - 0.5, w, 1.], t.text.alpha(0.12));
    }
    for junction in view.handles {
        shape = shape.rect([x(junction.x) - 0.5, 9., 1., h], t.accent.alpha(0.28));
    }
    // Sustain hold region: the level the gate carries between decay end and
    // gate off, shaded under the curve.
    let sx = x(view.sustain_start_x);
    let ex = x(view.sustain_end_x);
    if ex > sx {
        let sy = y(view.sustain_level);
        shape = shape.rect([sx, sy, ex - sx, y(0.) - sy], t.accent.alpha(0.16));
    }
    if view.samples.len() >= 2 {
        let last = view.samples.len() - 1;
        let points: Vec<[f32; 2]> = view
            .samples
            .iter()
            .enumerate()
            .map(|(i, &v)| [x(i as f32 / last as f32), y(v)])
            .collect();
        shape = shape.stroke(points, 2., t.accent);
    }
    let base = canvas(shape.view_box(width, height))
        .size(width, height)
        .key(format!("forge-shape-env{n}-trace"));
    let mut out = el()
        .size(width, height)
        .key(format!("forge-adsr{n}-preview"))
        .label(view.accessibility_label.clone())
        .help(view.accessibility_help.clone())
        .child(base.a11y_hidden());
    if !enabled {
        return out.disabled(true);
    }
    for layout in view.handles {
        out = out.child(handle(
            target,
            layout.handle,
            n,
            HandleGeom {
                cx: x(layout.x),
                cy: y(layout.level),
                width: w,
                strip_h: h,
                total_s: view.total_seconds,
            },
            t,
        ));
    }
    out
}

/// The retrigger choice lane: discrete stepping with the patch/DSP choice
/// names verbatim, because hosts must not invent aliases or parameter IDs.
fn retrigger_lane(
    draft: &Draft,
    view: &rizz_vm::forge::envelope::EnvelopeAdsrChoiceView,
    t: Tokens,
    cursor: Option<Cursor>,
    dock: &Dock,
) -> El {
    let key: &'static str = match view.key.as_str() {
        "env1.retrigger" => "env1.retrigger",
        "env2.retrigger" => "env2.retrigger",
        "env3.retrigger" => "env3.retrigger",
        _ => "env1.retrigger",
    };
    super::cohesive::choice_lane(
        draft.target(),
        key,
        super::cohesive::LaneText {
            label: view.accessibility_label.clone(),
            value: view.accessibility_value.clone(),
            help: view.accessibility_help.clone(),
            value_text: view.value.clone(),
        },
        cursor,
        t,
        dock,
    )
}

/// The cohesive ADSR section for envelope `n`, replacing the generic paged
/// grid for envelope groups. Every readout, caption, focus stop and drag
/// landmark is the shared view's; this host code owns only layout flow,
/// rasterization and input routing.
pub(super) fn view(
    s: &Studio,
    draft: &Draft,
    n: usize,
    t: Tokens,
    w: f32,
    enabled: bool,
    dock: &Dock,
) -> El {
    let width = w.max(280.);
    let side = side_width(s, width);
    let graph_width = side.unwrap_or(width);
    let control_width = side.map_or(width, |left| width - left - COLUMN_GAP);
    let height = envelope_adsr_required_height(graph_width < ENVELOPE_ADSR_COMPACT_WIDTH);
    let Ok(view) = envelope_adsr_view(draft, n, graph_width, height) else {
        return text("Envelope section unavailable")
            .font(LABEL)
            .color(t.secondary)
            .key("forge-adsr-error");
    };
    let state = &s.forge.controls;
    let target = draft.target();

    let title = text(view.title.clone())
        .font(LABEL)
        .color(t.accent)
        .key(format!("forge-adsr{n}-title"));
    let status = text(view.status_text.clone())
        .font(CAPTION)
        .color(t.secondary)
        .max_lines(1)
        .key(format!("forge-adsr{n}-status"))
        .label(view.accessibility_status.clone());
    let strip = super::shape_display::view(s, draft, &view, t, enabled);

    // The compact VM frame describes the graph column. Its 60pt tiles are
    // too narrow for the canonical millisecond readouts in NUMBER. Share the
    // independent controls column across each row, keeping knob height and
    // all input conversion, display precision and accessibility in tile().
    let lane = |cv: &EnvelopeAdsrScalarView, tile_width: f32| -> El {
        let Some(d) = descriptor(&cv.key) else {
            return el().key(format!("forge-adsr-missing-{}", cv.key));
        };
        // Canonical focus order is descriptor order in the section table, so
        // the roving grid cursor indexes stay honest across both renderings.
        let index = cv.focus_order - 1;
        let cursor = enabled.then_some(Cursor {
            section: state.group,
            index,
            selected: index == state.anchor,
            active: true,
        });
        tile(
            draft,
            d,
            &cv.caption,
            t,
            (tile_width, cv.bounds.height),
            cursor,
            (state, dock),
        )
        .key(format!("forge-tile-{}", d.key))
    };

    let lanes = |controls: &[EnvelopeAdsrScalarView], gap: f32| {
        let split_tile =
            side.map(|_| ((control_width + gap) / controls.len() as f32 - gap).floor());
        let mut out = row().gap(gap);
        for cv in controls {
            out = out.child(lane(cv, split_tile.unwrap_or(cv.bounds.width)));
        }
        out
    };
    let adsr_row = lanes(&view.adsr_controls, ROTARY_CONTROL_FLOW_SPACING).key("forge-adsr-lanes");
    let curve_row =
        lanes(&view.curve_controls, ENVELOPE_ADSR_CURVE_SPACING).key("forge-adsr-curve-lanes");

    let retrig = row()
        .center_y()
        .gap(8.)
        .key("forge-adsr-retrigger")
        .child(text("Retrigger").font(CAPTION).color(t.secondary))
        .child(retrigger_lane(
            draft,
            &view.retrigger,
            t,
            enabled.then_some(Cursor {
                section: state.group,
                index: 7,
                selected: state.anchor == 7,
                active: true,
            }),
            dock,
        ));

    // Canonical reset lane, scoped to the eight controls of the inspected
    // envelope exactly: matrix routes and the other two envelopes are
    // deliberately outside its scope. One press is one semantic edit.
    let reset_key = format!("forge-adsr{n}-reset");
    let reset_face = fx::button(
        t,
        reset_key.clone(),
        &view.reset.label,
        96.,
        false,
        enabled && view.reset.enabled,
        |_| {},
    )
    .label(view.reset.accessibility_label.clone())
    .help(view.reset.accessibility_help.clone());
    let reset = if enabled && view.reset.enabled {
        dock.button(reset_face, reset_key, move |s, _| {
            edit(s, target, move |draft| {
                reset_envelope(draft, n)?;
                Ok(())
            });
        })
    } else {
        reset_face
    };
    // Give the action precedence over the variable-length explanation.
    // In a split the old intrinsic text width pushed Reset outside the pane.
    let retrig = retrig.child(reset);
    let retrig = if side.is_some() {
        retrig
    } else if control_width >= 400. {
        retrig.child(
            text(view.retrigger_text.clone())
                .font(CAPTION)
                .color(t.secondary)
                .w(control_width - 352.)
                .truncate()
                .help_when_truncated(view.retrigger_text.clone()),
        )
    } else {
        retrig.help(view.retrigger_text.clone())
    };

    // Independent target selection: choosing an envelope only inspects it —
    // the selection is pager navigation state, never a patch mutation, and
    // each envelope retains its own values and target assignments.
    let mut selector = row().center_y().gap(4.).key("forge-env-select");
    if let Ok(selection) = envelope_target_selection_view(draft, n) {
        for target_view in &selection.targets {
            let select_key = format!("forge-env-select-{}", target_view.number);
            let chosen = target_view.number == n;
            let face = fx::button(
                t,
                select_key.clone(),
                &target_view.title,
                64.,
                chosen,
                enabled,
                |_| {},
            )
            .label(target_view.accessibility_label.clone())
            .help(target_view.accessibility_help.clone());
            let number = target_view.number;
            // All three stay ring stops even when already selected: the
            // cursor must never skip a visible target, and re-selecting the
            // inspected envelope is an idempotent no-op.
            let face = if enabled {
                dock.button(face, select_key, move |s, _| {
                    // Selection is navigation only: same semantics as the
                    // pager's own group stepping, never a draft edit.
                    let state = &mut s.forge.controls;
                    state.group = 4 + number;
                    state.anchor = 0;
                })
            } else {
                face
            };
            selector = selector.child(face);
        }
    }

    // Assigned-route visualization: patch topology rows beside the envelope
    // being inspected. Selection and editing remain matrix-owned; these rows
    // are read-only feedback, coloured by how each route uses the envelope.
    let mut routes = col().gap(2.).key(format!("forge-adsr{n}-routes")).child(
        text(view.routes_text.clone())
            .font(CAPTION)
            .color(t.secondary)
            .max_lines(1)
            .key(format!("forge-adsr{n}-routes-status")),
    );
    for assigned in &view.assigned_routes {
        let color = match assigned.role {
            EnvelopeRouteRole::Source => t.accent,
            EnvelopeRouteRole::Via => t.text,
        };
        routes = routes.child(
            text(assigned.summary.clone())
                .font(CAPTION)
                .color(color)
                .max_lines(1)
                .key(format!("forge-adsr{n}-route-{}", assigned.slot))
                .label(assigned.accessibility_label.clone()),
        );
    }

    let section_h = required_height(s, draft, n, width);
    if let Some(left) = side {
        return row()
            .key(format!("forge-adsr{n}"))
            .size(width, section_h)
            .gap(COLUMN_GAP)
            .child(
                col()
                    .size(left, section_h)
                    .gap(ENVELOPE_ADSR_SPACING)
                    .child(selector)
                    .child(title)
                    .child(strip)
                    .child(status.w(left))
                    .child(routes.w(left)),
            )
            .child(
                col()
                    .size(control_width, section_h)
                    .gap(ENVELOPE_ADSR_SPACING)
                    .child(adsr_row)
                    .child(curve_row)
                    .child(retrig)
                    .child(
                        text(view.retrigger_text)
                            .key("forge-adsr-retrigger-hint")
                            .font(CAPTION)
                            .color(t.secondary)
                            .size(control_width, HINT_HEIGHT)
                            .wrap(),
                    ),
            );
    }
    col()
        .key(format!("forge-adsr{n}"))
        .size(width, section_h)
        .gap(ENVELOPE_ADSR_SPACING)
        .child(selector)
        .child(title)
        .child(strip)
        .child(status)
        .child(adsr_row)
        .child(el().h(ENVELOPE_ADSR_SPACING))
        .child(curve_row)
        .child(el().h(ENVELOPE_ADSR_SPACING))
        .child(retrig)
        .child(routes)
}
