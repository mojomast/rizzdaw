//! Cohesive ADSR envelope section: the shared host-neutral contract rendered
//! with Rune chrome. Status copy, focus order, preview geometry, samples and
//! drag transactions come from `rizz_vm::forge::envelope`; layout flow, pixels,
//! input routing and scrolling stay host-owned here.
use super::super::{Studio, fx};
use super::controls::{Cursor, tile};
use super::dock::Dock;
use super::edit;
use rizz_dsp::forge::params::{DESCRIPTORS, Descriptor};
use rizz_vm::forge::analysis::EnvelopeShape;
use rizz_vm::forge::control::{
    ROTARY_CONTROL_COMPACT_SIZE, ROTARY_CONTROL_EXPANDED_SIZE, ROTARY_CONTROL_FLOW_SPACING,
};
use rizz_vm::forge::envelope::{
    ENVELOPE_ADSR_COMPACT_PREVIEW_HEIGHT, ENVELOPE_ADSR_COMPACT_WIDTH, ENVELOPE_ADSR_CURVE_SPACING,
    ENVELOPE_ADSR_EXPANDED_PREVIEW_HEIGHT, ENVELOPE_ADSR_RETRIGGER_HEIGHT, ENVELOPE_ADSR_SPACING,
    ENVELOPE_ADSR_STATUS_HEIGHT, ENVELOPE_ADSR_TITLE_HEIGHT, EnvelopeAdsrScalarView, EnvelopeDrag,
    EnvelopeHandle, EnvelopeRouteRole, envelope_adsr_required_height, envelope_adsr_view,
    envelope_target_selection_view, reset_envelope,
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

const COLUMN_GAP: f32 = 16.;
const CONTROL_WIDTH: f32 = 464.;
const BUTTON_HEIGHT: f32 = 30.; // fx::button is taller than the VM choice lane.
const ROUTE_GAP: f32 = 2.;
// Two CAPTION lines, including the long restart explanation.
const HINT_HEIGHT: f32 = 32.;
// With all seven controls in one row, keep at least as much usable plot
// height as the expanded split and leave room for an exact-value target.
const LARGE_TILE_HEIGHT: f32 = 144.;
const WIDE_PREVIEW_MIN: f32 = 200.;
pub(super) const NAV_HEIGHT: f32 = BUTTON_HEIGHT + ENVELOPE_ADSR_SPACING;

// With the keybed open at 1024×576, 123 pt remain below the editor bar.
// Keep the entire trace and all seven readouts in view together.
pub(super) fn short_performance(s: &Studio, width: f32, body_h: f32) -> bool {
    width >= 1000.
        && body_h < 240.
        && s.page == crate::Page::Devices
        && !s.forge.playable
        && s.forge
            .editor
            .as_ref()
            .is_some_and(|e| e.keybed.expanded(false))
}

fn side_width(s: &Studio, width: f32) -> Option<f32> {
    let left = width - COLUMN_GAP - CONTROL_WIDTH;
    // The shallow Compose dock can give up the secondary plot to keep
    // the controls visible. Elsewhere split only if both plots still fit.
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::mounted(s, crate::workspace::Panel::Forge)
        && !crate::workspace::maximized(s)
        && width >= 800.
    {
        return Some(left.min(ENVELOPE_ADSR_COMPACT_WIDTH - 1.));
    }
    let _ = s;
    (left >= super::shape_display::BOTH_PLOTS_WIDTH).then_some(left)
}

/// Minimum section and plot heights. The editor scrolls below this size.
fn heights(width: f32, side: Option<f32>, routes: usize) -> (f32, f32) {
    let compact = side.unwrap_or(width) < ENVELOPE_ADSR_COMPACT_WIDTH;
    let (preview, tile) = if compact {
        (
            ENVELOPE_ADSR_COMPACT_PREVIEW_HEIGHT,
            ROTARY_CONTROL_COMPACT_SIZE,
        )
    } else {
        (
            ENVELOPE_ADSR_EXPANDED_PREVIEW_HEIGHT,
            ROTARY_CONTROL_EXPANDED_SIZE,
        )
    };
    // Selector and routes status, plus one caption and gap per assignment.
    let chrome =
        BUTTON_HEIGHT + 2. * ENVELOPE_ADSR_SPACING + 16. + routes as f32 * (16. + ROUTE_GAP);
    if side.is_none() {
        let height = envelope_adsr_required_height(compact)
            + chrome
            + (BUTTON_HEIGHT - ENVELOPE_ADSR_RETRIGGER_HEIGHT).max(0.)
            + 2. * ENVELOPE_ADSR_SPACING;
        return (height, preview);
    }
    let labels = chrome
        + ENVELOPE_ADSR_TITLE_HEIGHT
        + ENVELOPE_ADSR_STATUS_HEIGHT
        + 2. * ENVELOPE_ADSR_SPACING;
    let controls = 2. * tile.height
        + ENVELOPE_ADSR_RETRIGGER_HEIGHT.max(BUTTON_HEIGHT)
        + HINT_HEIGHT
        + 3. * ENVELOPE_ADSR_SPACING;
    let height = controls.max(labels + preview);
    (height, height - labels)
}

fn route_count(draft: &Draft, n: usize) -> usize {
    let source = format!("env{n}");
    draft.routes_from(&source).len() + draft.routes_via(&source).len()
}

pub(super) fn required_height(s: &Studio, draft: &Draft, n: usize, width: f32) -> f32 {
    // editor::view budgets 28 pt for the group buttons.
    // Reserve the difference in the parent only, outside the painted section.
    heights(width, side_width(s, width), route_count(draft, n)).0 + (BUTTON_HEIGHT - 28.)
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
        // A graph handle is a pointer target, not a new keyboard owner.
        // Blurring the editor here would release a held performance key.
        .preserve_focus_on_press(true)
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
    (width, height): (f32, f32),
    enabled: bool,
) -> El {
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
    (w, available_h): (f32, f32),
    enabled: bool,
    dock: &Dock,
) -> El {
    let width = w.max(280.);
    let short = short_performance(s, width, available_h);
    let group = short.then(|| super::controls::group_nav(s, t, 312., enabled, dock));
    let split = side_width(s, width);
    let (minimum, preview) = heights(width, split, route_count(draft, n));
    let section_h = available_h.max(minimum);
    // A split already budgets the selector, labels and every route in the
    // graph column. In a tall editor put both plots above a single control
    // row, reserving two extra gaps for that row and the retrigger lane.
    let plot_space = preview + (section_h - minimum);
    // Leave 280 pt of usable trace when the collapsed keyboard bar and
    // assigned routes share a 900 pt window. Expand dials into surplus room.
    let under = BUTTON_HEIGHT + 2. * ENVELOPE_ADSR_SPACING;
    let wide_tile_h = (plot_space - under - 280.).clamp(100., LARGE_TILE_HEIGHT);
    let below_plot = wide_tile_h + under;
    let wide = !short
        && split.is_some()
        && width >= 2. * CONTROL_WIDTH + COLUMN_GAP
        && plot_space >= LARGE_TILE_HEIGHT + under + WIDE_PREVIEW_MIN;
    let side = split.filter(|_| !wide);
    let preview_h = if short {
        available_h - NAV_HEIGHT
    } else if wide {
        plot_space - below_plot
    } else {
        plot_space
    };
    let graph_width = if short {
        width
            - 7. * 90.
            - 2. * COLUMN_GAP
            - 3. * ROTARY_CONTROL_FLOW_SPACING
            - 2. * ENVELOPE_ADSR_CURVE_SPACING
    } else {
        side.unwrap_or(width)
    };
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
    let mut title = row().center_y().gap(12.).child(title);
    if graph_width >= super::shape_display::BOTH_PLOTS_WIDTH {
        let hint = if enabled { "Drag points · " } else { "" };
        title = title.child(
            text(format!(
                "{hint}Preview {:.0} ms · {:.0} ms hold",
                view.preview.total_seconds * 1000.,
                EnvelopeShape::PREVIEW_HOLD_S * 1000.
            ))
            .key("forge-adsr-timing")
            .font(CAPTION)
            .color(t.secondary),
        );
    }
    let status = text(view.status_text.clone())
        .font(CAPTION)
        .color(t.secondary)
        .truncate()
        .help_when_truncated(view.status_text.clone())
        .key(format!("forge-adsr{n}-status"))
        .label(view.accessibility_status.clone());
    let strip = super::shape_display::view(s, draft, &view, t, preview_h, enabled);

    // The compact VM frame describes the graph column. Its 60pt tiles are
    // too narrow for the canonical millisecond readouts in NUMBER. Share the
    // independent controls column across each row. In the wide layout use
    // equal tile widths across the four stages and three bend controls.
    let wide_tile = ((width
        - COLUMN_GAP
        - 3. * ROTARY_CONTROL_FLOW_SPACING
        - 2. * ENVELOPE_ADSR_CURVE_SPACING)
        / 7.)
        .floor();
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
        let tile_height = if short {
            preview_h.min(LARGE_TILE_HEIGHT)
        } else if wide {
            wide_tile_h
        } else if side.is_some() {
            (cv.bounds.height + ((section_h - minimum) / 2.).floor()).min(LARGE_TILE_HEIGHT)
        } else {
            cv.bounds.height
        };
        tile(
            draft,
            d,
            &cv.caption,
            t,
            (tile_width, tile_height),
            cursor,
            (state, dock),
        )
        .key(format!("forge-tile-{}", d.key))
    };

    let lanes = |controls: &[EnvelopeAdsrScalarView], gap: f32| {
        let available = side.map_or(control_width.min(CONTROL_WIDTH), |_| control_width);
        let tile_width = if short {
            90.
        } else if wide {
            wide_tile
        } else {
            ((available + gap) / controls.len() as f32 - gap).floor()
        };
        let mut out = row().gap(gap);
        for cv in controls {
            out = out.child(lane(cv, tile_width));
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
                .key("forge-adsr-retrigger-hint")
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

    if let Some(group) = group {
        let details = view
            .assigned_routes
            .iter()
            .map(|route| route.summary.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let hint = if details.is_empty() {
            "Drag envelope points".to_owned()
        } else {
            format!("{} routes · Modulation", view.assigned_routes.len())
        };
        let bar = row()
            .center_y()
            .gap(12.)
            .h(BUTTON_HEIGHT)
            .child(group)
            .child(selector)
            .child(retrig.help(view.retrigger_text))
            .child(
                text(hint)
                    .font(CAPTION)
                    .color(t.secondary)
                    .key(format!("forge-adsr{n}-routes-status"))
                    .help(format!("{}\n{details}", view.status_text)),
            );
        return col()
            .key(format!("forge-adsr{n}"))
            .size(width, available_h)
            .gap(ENVELOPE_ADSR_SPACING)
            .child(bar)
            .child(
                row()
                    .gap(COLUMN_GAP)
                    .child(strip)
                    .child(adsr_row)
                    .child(curve_row),
            );
    }

    // Assigned-route visualization: patch topology rows beside the envelope
    // being inspected. Selection and editing remain matrix-owned; these rows
    // are read-only feedback, coloured by how each route uses the envelope.
    let mut routes = col()
        .gap(ROUTE_GAP)
        .key(format!("forge-adsr{n}-routes"))
        .child(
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
                .truncate()
                .help_when_truncated(assigned.summary.clone())
                .key(format!("forge-adsr{n}-route-{}", assigned.slot))
                .label(assigned.accessibility_label.clone()),
        );
    }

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
    let body = col()
        .key(format!("forge-adsr{n}"))
        .size(width, section_h)
        .gap(ENVELOPE_ADSR_SPACING)
        .child(selector)
        .child(title)
        .child(strip)
        .child(status);
    let body = if wide {
        body.child(row().gap(COLUMN_GAP).child(adsr_row).child(curve_row))
    } else {
        body.child(adsr_row)
            .child(el().h(ENVELOPE_ADSR_SPACING))
            .child(curve_row)
            .child(el().h(ENVELOPE_ADSR_SPACING))
    };
    body.child(retrig).child(routes)
}

#[cfg(test)]
mod geometry_tests {
    use super::*;
    use crate::forge;
    use rizzdaw_rune::design::Direction;
    use rune::{Cx, Env, Runtime};
    use serde_json::json;

    fn open_envelope() -> anyhow::Result<(rizzdaw_cli::Staging, Studio)> {
        let (dir, mut song) = forge::staged_afterglow()?;
        let track = song.ctl.add_forge_track("Gold Finch")?;
        song.reindex();
        let target = Target {
            track,
            slot: song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument()
                .unwrap()
                .id,
            revision: song.ctl.document_revision(),
        };
        let mut s = Studio::new(song);
        forge::editor::open(&mut s, target, None);
        forge::stop_audition(&mut s);
        s.forge.controls.group = 5;
        Ok((dir, s))
    }

    #[test]
    fn shape_fits_the_editor_below_the_mode_rail() -> anyhow::Result<()> {
        let (_dir, s) = open_envelope()?;
        // Editor space remaining in the 1024×576 and 1440×900 captures,
        // after the 38 pt instrument rail and Studio chrome.
        let mut rt = Runtime::new(
            s,
            |s: &Studio, cx: &mut Cx<Studio>| {
                let (w, h) = cx.window_size();
                let editor = s.forge.editor.as_ref().unwrap();
                forge::editor::view(s, editor, Direction::Precision.tokens(), w, h)
            },
            (1024., 387.),
            Env::new(true, 1.),
        );
        for (width, height) in [(1024., 387.), (1280., 531.), (1440., 711.), (1024., 387.)] {
            rt.set_viewport((width, height), 1.);
            rt.frame(0.016);
            rt.settle_all();
            assert!(rt.overflow_warnings().is_empty());
            let rect = |key: &str| rt.presented(key).unwrap().0;
            // Keep the same scroll owner for focus continuity. Its content
            // should fit without requiring a scroll at these dimensions.
            assert_eq!(rect("forge-viewport"), [0., 0., width, height]);
            let [left, y, w, h] = rect("forge-editor");
            assert!(left >= 0. && y >= 0. && left + w <= width && y + h <= height);
            let [_, top, _, h] = rect("forge-sound-page");
            let [x, y, w, section_h] = rect("forge-adsr1");
            assert!(x + w <= width && y + section_h <= top + h && top + h <= height);
            let [ex, ey, ew, eh] = rect("forge-adsr1-preview");
            let [fx, fy, fw, fh] = rect("forge-shape-filter1-response");
            let [ax, ay, _, _] = rect("forge-tile-env1.attack");
            assert!(ex + ew <= fx && fx + fw <= x + w && ey == fy && eh == fh);
            if height == 711. {
                // Both plots gain usable area; the controls and route status
                // occupy the space that used to be empty below the editor.
                assert!(ew >= 1000. && eh >= 280. && fy + fh <= ay);
                let [rx, ry, rw, _] = rect("forge-tile-env1.release");
                let [bx, by, _, _] = rect("forge-tile-env1.attack_curve");
                assert!(rx + rw <= bx && ry == ay && by == ay);
                let [_, bottom, _, line] = rect("forge-adsr1-routes-status");
                assert!(height - bottom - line <= 16.);
                assert!(rect("forge-deep-env1.attack")[2] >= 88.);
                assert!(rect("forge-readout-env1.attack")[3] >= 24.);
            } else {
                assert!(fx + fw <= ax && ew >= 340. && eh >= 160.);
                assert!(rect("forge-deep-env1.attack")[2] >= 56.);
            }
            for key in [
                "forge-readout-env1.release",
                "forge-readout-env1.release_curve",
                "forge-adsr1-reset",
                "forge-adsr-retrigger-hint",
                "forge-adsr1-routes-status",
            ] {
                let [left, row, rw, rh] = rect(key);
                assert!(
                    left >= x && left + rw <= x + w && row + rh <= y + section_h,
                    "{key}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn wide_shape_scales_the_live_drag_and_cancels_with_routes_intact() -> anyhow::Result<()> {
        let (_dir, mut s) = open_envelope()?;
        let draft = &mut s.forge.editor.as_mut().unwrap().draft;
        draft.set("env1.sustain", json!(0.5)).unwrap();
        draft
            .route(
                1,
                Some(json!({"slot":1,"source":"env1","dest":"filter1.cutoff","depth":0.25})),
            )
            .unwrap();
        let before = draft.patch().clone();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| forge::view(s, 1440., 749.),
            (1440., 749.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        rt.settle_all();
        let [_, top, _, height] = rt.presented("forge-adsr1-preview").unwrap().0;
        let [_, row, _, line] = rt.presented("forge-adsr1-route-1").unwrap().0;
        assert!(height >= 280. && row + line <= 749.);
        let handle = "forge-adsr-handle-decay-time-and-sustain-level";
        let (x, y) = rt.find(handle).unwrap();
        assert!((y - top - height / 2.).abs() < 1.);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - (height - 18.) / 4.);
        rt.frame(0.016);
        assert!(rt.state.forge.controls.env_drag.is_some());
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert!((draft.plain("env1.sustain").unwrap() - 0.75).abs() < 0.001);
        rt.cancel_pointer();
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.state.forge.controls.env_drag.is_none());
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.patch(),
            &before
        );
        assert!((rt.find(handle).unwrap().1 - y).abs() < 1.);
        Ok(())
    }

    #[test]
    fn split_keeps_handles_inside_the_envelope_and_tracks_filter_edits() -> anyhow::Result<()> {
        let (_dir, mut s) = open_envelope()?;
        let draft = &mut s.forge.editor.as_mut().unwrap().draft;
        draft
            .route(
                1,
                Some(json!({"slot":1,"source":"env1","dest":"filter1.cutoff","depth":0.25})),
            )
            .unwrap();
        // The 176 pt plot and 8 pt gap fit at 464, leaving a 280 pt envelope.
        let mut rt = Runtime::new(
            s,
            |s: &Studio, cx: &mut Cx<Studio>| {
                let t = Direction::Precision.tokens();
                let dock = Dock::new(s, "forge-tab-Sound", t.accent);
                let draft = &s.forge.editor.as_ref().unwrap().draft;
                col().child(view(s, draft, 1, t, cx.window_size(), true, &dock))
            },
            (463., 700.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        assert!(rt.find("forge-shape-filter1-response").is_none());
        assert_eq!(rt.presented("forge-adsr1-preview").unwrap().0[2], 463.);
        rt.set_viewport((464., 480.), 1.);
        rt.settle_all();
        rt.frame(0.016);
        let [x, y, w, h] = rt.presented("forge-adsr1-preview").unwrap().0;
        assert_eq!((w, h), (280., 96.));
        let filter = "forge-shape-filter1-response";
        let [fx, _, fw, _] = rt.presented(filter).unwrap().0;
        assert_eq!((fx - x - w, fw), (8., 176.));
        for key in [
            "attack-time",
            "decay-time-and-sustain-level",
            "release-time",
        ] {
            let [hx, hy, hw, hh] = rt.presented(&format!("forge-adsr-handle-{key}")).unwrap().0;
            assert!(hx >= x && hy >= y && hx + hw <= x + w && hy + hh <= y + h);
        }
        let [_, top, _, height] = rt.presented("forge-adsr1").unwrap().0;
        let [_, last, _, row_h] = rt.presented("forge-adsr1-route-1").unwrap().0;
        assert!(last + row_h <= top + height);
        rt.set_viewport((464., 700.), 1.);
        rt.frame(0.016);
        rt.settle_all();
        let [_, _, ew, eh] = rt.presented("forge-adsr1-preview").unwrap().0;
        assert_eq!((ew, eh), (280., 316.));
        assert_eq!(rt.presented(filter).unwrap().0[3], eh);
        for (cutoff, hz) in [(0., "20 Hz"), (1., "20000 Hz")] {
            rt.update(|s, tx| {
                let draft = &mut s.forge.editor.as_mut().unwrap().draft;
                draft.set("filter1.cutoff", json!(cutoff)).unwrap();
                tx.instant();
            });
            rt.frame(0.016);
            assert!(rt.elements().iter().any(|e| !e.exiting
                && e.key.as_deref() == Some(filter)
                && e.label.as_deref().is_some_and(|label| label.contains(hz))));
        }
        Ok(())
    }
}
