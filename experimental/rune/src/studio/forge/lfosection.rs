//! Cohesive LFO rate + phase section: the shared host-neutral contract
//! rendered with Rune chrome. Copy, focus order, choice invariants, preview
//! analysis and lane geometry come from `rizz_vm::forge::lfo`; layout flow,
//! pixels, input routing and scrolling stay host-owned here.
use super::super::Studio;
use super::controls::{Cursor, tile};
use super::dock::Dock;
use super::edit;
use rizz_dsp::forge::params::{DESCRIPTORS, Descriptor};
use rizz_vm::forge::control::{ROTARY_CONTROL_FLOW_SPACING, ScalarControl};
use rizz_vm::forge::lfo::{
    LFO_SECTION_COMPACT_WIDTH, LFO_SECTION_SPACING, LfoChoiceView, LfoControlActivity,
    LfoPreviewKind, LfoSectionView, lfo_key, lfo_section_required_height, lfo_section_view,
};
use rizz_vm::forge::{Draft, Target};
use rizzdaw_rune::design::{CAPTION, LABEL, Tokens};
use rune::{El, Shape, canvas, col, el, row, text};

/// Deep-editor group indexes 8..=11 are LFOs 1..=4, matching the canonical
/// section ordering the pager already uses. Groups 12..=15 are the Steps
/// grids, which stay generic paged surfaces.
pub(super) fn lfo_number(section: usize) -> Option<usize> {
    (8..=11).contains(&section).then(|| section - 7)
}

/// Height the sound page must allocate for the cohesive section at this
/// width, including the pager navigation row the host adds above the
/// canonical section content.
pub(super) fn required_height(width: f32) -> f32 {
    let compact = width < LFO_SECTION_COMPACT_WIDTH;
    28. + 6. + lfo_section_required_height(compact)
}

fn descriptor(key: &str) -> Option<&'static Descriptor> {
    DESCRIPTORS.iter().find(|d| d.key == key)
}

/// One step of a choice lane, skipping options the canonical patch
/// invariants disable. The shared contract evaluates enabled state against
/// the whole draft — rate pattern, free/sync, origin and global — so an
/// arrow key never lands on a combination validation would reject, and never
/// appears dead when the immediate neighbour is disabled.
fn step_choice(s: &mut Studio, target: Target, n: usize, suffix: &'static str, delta: f64) {
    edit(s, target, move |draft| {
        let width = 280.;
        let height = lfo_section_required_height(true);
        let view = lfo_section_view(draft, n, width, height)?;
        let lane = match suffix {
            "shape" => &view.shape,
            "sync" => &view.sync,
            "origin" => &view.origin,
            "global" => &view.global,
            _ => &view.bipolar,
        };
        let count = lane.choices.len();
        if count == 0 {
            return Err("Forge LFO choice lane is empty".into());
        }
        let current = lane.choices.iter().position(|c| c.selected).unwrap_or(0) as isize;
        let step = if delta < 0. { -1isize } else { 1isize };
        // Canonical scalar stepping clamps at the ends of the choice list:
        // disabled options are skipped in the step direction, but the walk
        // never wraps around to the opposite end. Every other choice surface
        // reaches this same behavior through ScalarControl's clamped wire
        // conversion; the custom path exists only for invariant-aware skips.
        let mut index = current;
        loop {
            let next = index + step;
            if next < 0 || next >= count as isize {
                break;
            }
            index = next;
            if lane.choices[index as usize].enabled {
                break;
            }
        }
        if !lane.choices[index as usize].enabled || index == current {
            // Clamped at the end (or every further choice disabled): the
            // canonical no-op, exactly like a clamped scalar step.
            return Ok(());
        }
        let key = lfo_key(n, suffix).ok_or_else(|| "Unsupported Forge LFO choice".to_owned())?;
        let control = ScalarControl::bind(draft, key)
            .ok_or_else(|| "Missing Forge LFO choice control".to_owned())?;
        let normalized = if count <= 1 {
            0.
        } else {
            index as f64 / (count - 1) as f64
        };
        control.apply(
            draft,
            rizz_vm::forge::control::Gesture::SetPosition(normalized),
        )?;
        Ok(())
    })
}

/// One invariant-aware choice lane (shape, division, origin, global or
/// bipolar). Chrome and keyboard behaviour come from the shared cohesive
/// helper; only the stepping is LFO-specific so disabled options are
/// skipped. The value readout carries the disabled reason when the current
/// neighbour is unavailable, so the musician learns why from the lane.
fn choice(
    view: &LfoChoiceView,
    target: Target,
    n: usize,
    suffix: &'static str,
    cursor: Option<Cursor>,
    t: Tokens,
    dock: &Dock,
) -> El {
    let key = lfo_key(n, suffix).unwrap_or("lfo1.shape");
    let current = view.choices.iter().find(|c| c.selected);
    let value_text = current
        .map(|c| c.label.clone())
        .unwrap_or(view.value.clone());
    let mut help = view.accessibility_help.clone();
    if let Some(reason) = view
        .choices
        .iter()
        .filter(|c| !c.enabled)
        .find_map(|c| c.disabled_reason.clone())
    {
        help.push_str(" Some options are unavailable: ");
        help.push_str(&reason);
    }
    // Same chrome as the shared cohesive choice lane, but stepping skips
    // invariant-disabled options — generic stepping would land on
    // combinations whole-patch validation rejects.
    let elem_key = format!("forge-deep-{key}");
    let id = ChoiceId { target, n, suffix };
    let face = row()
        .center_y()
        .gap(4.)
        .key(elem_key.clone())
        .role("slider")
        .label(view.accessibility_label.clone())
        .a11y_value(view.accessibility_value.clone())
        .help(format!(
            "{help} Page Up/Down selects a control. Arrows step the choice."
        ))
        .child(chevron(id, &elem_key, "‹", -1., "back", cursor, t))
        .child(
            text(value_text)
                .font(rizzdaw_rune::design::NUMBER)
                .color(t.text)
                .max_lines(1)
                .key(format!("{elem_key}-value")),
        )
        .child(chevron(id, &elem_key, "›", 1., "forward", cursor, t));
    finish_choice(face, elem_key, id, cursor, t, dock)
}

/// One choice lane's identity: the instrument target plus the modulator
/// index and choice suffix the invariant-aware stepping path resolves.
#[derive(Clone, Copy)]
struct ChoiceId {
    target: Target,
    n: usize,
    suffix: &'static str,
}

/// The chevrons are real hit zones stepping backwards or forwards through
/// the same invariant-aware path as the keyboard, so pointer and ring edits
/// are indistinguishable in the draft.
fn chevron(
    id: ChoiceId,
    elem_key: &str,
    glyph: &'static str,
    delta: f64,
    zone: &str,
    cursor: Option<Cursor>,
    t: Tokens,
) -> El {
    rune::el()
        .key(format!("{elem_key}-{zone}"))
        .padding(4.)
        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            // Same keyboard seating as the lane body: a chevron click is a
            // choice edit on this lane, so the anchor must follow.
            if let Some(cursor) = cursor {
                cursor.move_by(s, tx, 0);
            }
            step_choice(s, id.target, id.n, id.suffix, delta);
            tx.instant();
        })
        .child(text(glyph).font(LABEL).color(t.accent))
}

fn finish_choice(
    face: El,
    elem_key: String,
    id: ChoiceId,
    cursor: Option<Cursor>,
    t: Tokens,
    dock: &Dock,
) -> El {
    use super::dock::Gesture;
    let Some(cursor) = cursor else {
        return face.disabled(true);
    };
    let face = face
        .focus_ring(2., 1., t.text)
        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            // Seat the keyboard exactly like a wheel edit so arrows edit the
            // lane just clicked rather than a stale neighbour or nothing.
            cursor.move_by(s, tx, 0);
            step_choice(s, id.target, id.n, id.suffix, 1.);
            tx.instant();
        })
        .on_wheel(move |s: &mut Studio, wheel, tx| {
            if wheel.cancelled || wheel.momentum || wheel.mods.cmd || wheel.mods.alt {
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
            cursor.move_by(s, tx, 0);
            step_choice(s, id.target, id.n, id.suffix, f64::from(ticks));
            true
        })
        .on_step(move |s: &mut Studio, delta, _| {
            step_choice(s, id.target, id.n, id.suffix, delta as f64)
        })
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            match ev.key {
                rune::Key::PageUp => cursor.move_by(s, tx, -1),
                rune::Key::PageDown => cursor.move_by(s, tx, 1),
                rune::Key::Left | rune::Key::Down => {
                    step_choice(s, id.target, id.n, id.suffix, -1.)
                }
                rune::Key::Right | rune::Key::Up => step_choice(s, id.target, id.n, id.suffix, 1.),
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
        Gesture::Step(delta, _) => step_choice(s, id.target, id.n, id.suffix, f64::from(delta)),
        Gesture::Page(delta) => cursor.move_by(s, tx, delta),
        _ => (),
    })
}

/// Canonical modulation preview: the waveform generated through the shared
/// DSP modulator at the fixed 120 BPM fixture, with the delay/fade gate
/// depth overlaid when active. A structural rate pattern renders as
/// proportional step segments rather than approximating phase. Read-only in
/// this contract, so it is not a keyboard stop.
fn preview_strip(view: &LfoSectionView, t: Tokens) -> El {
    let width = view.preview.bounds.width;
    let height = view.preview.bounds.height;
    let n = view.number;
    let mut shape = Shape::new().rect([0., 0., width, height], t.text.alpha(0.16));
    match view.preview.kind {
        LfoPreviewKind::Waveform => {
            shape = shape.rect([0., height * 0.5 - 0.5, width, 1.], t.text.alpha(0.4));
            let points: Vec<[f32; 2]> = if view.preview.samples.len() < 2 {
                Vec::new()
            } else {
                let last = view.preview.samples.len() - 1;
                view.preview
                    .samples
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| {
                        [
                            i as f32 / last as f32 * width,
                            height * 0.5 - v.clamp(-1., 1.) * height * 0.46,
                        ]
                    })
                    .collect()
            };
            if !points.is_empty() {
                shape = shape.stroke(points, 1.6, t.accent);
            }
            if let Some(gate) = &view.preview.gate_samples {
                let gate_points: Vec<[f32; 2]> = if gate.len() < 2 {
                    Vec::new()
                } else {
                    let last = gate.len() - 1;
                    gate.iter()
                        .enumerate()
                        .map(|(i, &v)| {
                            [
                                i as f32 / last as f32 * width,
                                height - v.clamp(0., 1.) * height * 0.92 - height * 0.04,
                            ]
                        })
                        .collect()
                };
                if !gate_points.is_empty() {
                    shape = shape.stroke(gate_points, 1.2, t.text.alpha(0.55));
                }
            }
        }
        LfoPreviewKind::RatePattern => {
            if let Some(pattern) = &view.preview.pattern {
                let total = pattern.total_ticks.max(1) as f32;
                let mut x = 0.;
                for (index, step) in pattern.steps.iter().enumerate() {
                    let w = step.length_ticks.max(0) as f32 / total * width;
                    let shade = if index % 2 == 0 { 0.3 } else { 0.2 };
                    shape = shape.rect([x, 0., w.max(1.), height], t.accent.alpha(shade));
                    x += w;
                }
            }
        }
        LfoPreviewKind::Unavailable => {}
    }
    let mut out = el()
        .size(width, height)
        .key(format!("forge-lfo{n}-preview"))
        .label(view.preview.accessibility_label.clone())
        .help(view.preview.accessibility_help.clone())
        .child(
            canvas(shape.view_box(width, height))
                .size(width, height)
                .a11y_hidden(),
        );
    if view.preview.kind == LfoPreviewKind::RatePattern
        && let Some(pattern) = &view.preview.pattern
    {
        let mut labels = row().gap(4.);
        for step in pattern.steps.iter().take(16) {
            labels = labels.child(
                text(format!("{}·{}", step.length, step.rate))
                    .font(CAPTION)
                    .color(t.secondary),
            );
        }
        out = out.child(
            el().size(width, height)
                .a11y_hidden()
                .child(col().padding(2.).child(el().h(height - 16.)).child(labels)),
        );
    }
    out
}

/// Render the cohesive section for LFO `n` (one-based) at width `w`.
/// Canonical geometry is validated by the shared frame; the section never
/// shrinks below the hit-target sizes the contract requires.
pub(super) fn view(
    s: &Studio,
    draft: &Draft,
    n: usize,
    t: Tokens,
    w: f32,
    enabled: bool,
    dock: &Dock,
) -> El {
    let compact = w < LFO_SECTION_COMPACT_WIDTH;
    let height = lfo_section_required_height(compact);
    let view = match lfo_section_view(draft, n, w, height) {
        Ok(view) => view,
        Err(e) => {
            return col()
                .size(w, height)
                .key(format!("forge-lfo{n}"))
                .child(text(e).font(CAPTION).color(t.secondary));
        }
    };
    let state = &s.forge.controls;
    let section = state.group;
    let target = draft.target();
    let cursor = |focus_order: usize| {
        let index = focus_order - 1;
        if enabled {
            Some(Cursor {
                section,
                index,
                selected: state.anchor == index,
                active: true,
            })
        } else {
            None
        }
    };
    let mut body = col()
        .size(w, height)
        .key(format!("forge-lfo{n}"))
        .role("group")
        .label(format!("LFO {n} rate and phase"))
        .gap(LFO_SECTION_SPACING);
    body = body.child(
        text(view.title.clone())
            .font(CAPTION)
            .color(t.accent)
            .key(format!("forge-lfo{n}-title")),
    );
    body = body.child(
        text(view.status_text.clone())
            .font(CAPTION)
            .color(t.secondary)
            .key(format!("forge-lfo{n}-status"))
            .label(view.accessibility_status.clone()),
    );
    // Choice lanes: shape + division share the first row, origin/global/
    // bipolar the second, at the canonical split widths.
    let lanes = [
        (&view.shape, "shape", 1usize),
        (&view.sync, "sync", 2),
        (&view.origin, "origin", 3),
        (&view.global, "global", 4),
        (&view.bipolar, "bipolar", 5),
    ];
    let mut first = row().gap(rizz_vm::forge::lfo::LFO_SECTION_CHOICE_SPACING);
    let mut second = row().gap(rizz_vm::forge::lfo::LFO_SECTION_CHOICE_SPACING);
    for (lane, suffix, order) in lanes {
        let lane_el = choice(lane, target, n, suffix, cursor(order), t, dock);
        let width = lane.bounds.width;
        let captioned = col()
            .w(width)
            .gap(2.)
            .child(
                text(lane.caption.clone())
                    .font(CAPTION)
                    .color(t.secondary)
                    .max_lines(1),
            )
            .child(lane_el);
        if order <= 2 {
            first = first.child(captioned);
        } else {
            second = second.child(captioned);
        }
    }
    body = body.child(first.key(format!("forge-lfo{n}-choices")));
    body = body.child(second);
    body = body.child(preview_strip(&view, t));
    // Scalar lanes: canonical focus order is the SCALAR_SUFFIXES order,
    // 6..=12. Inactive lanes stay visible but dimmed, carrying the reason in
    // their help; latent edits remain possible without implying an audible
    // effect.
    let mut scalars = row().gap(ROTARY_CONTROL_FLOW_SPACING);
    let mut scalar_rows: Vec<rune::El> = Vec::new();
    for (index, lane) in view.scalar_controls.iter().enumerate() {
        let Some(d) = descriptor(&lane.key) else {
            continue;
        };
        let size = lane.bounds;
        let focus_order = index + 6;
        // Inactive lanes stay keyboard-reachable in canonical order — they
        // hold latent patch state the musician may preconfigure — but render
        // dimmed with the reason, never implying an audible effect.
        let cur = cursor(focus_order);
        let mut tile_el = tile(
            draft,
            d,
            &lane.caption,
            t,
            (size.width, size.height),
            cur,
            (state, dock),
        )
        .key(format!("forge-tile-{}", d.key));
        if lane.activity == LfoControlActivity::Inactive {
            tile_el = tile_el.opacity(0.45).help(format!(
                "{} Currently {}.",
                lane.accessibility_help, lane.activity_text
            ));
        }
        if compact {
            scalar_rows.push(tile_el);
        } else {
            scalars = scalars.child(tile_el);
        }
    }
    if compact {
        let mut grid = col().gap(LFO_SECTION_SPACING * 2.);
        let mut rows = scalars_into_rows(scalar_rows, 4);
        for r in rows.drain(..) {
            grid = grid.child(r);
        }
        body = body.child(grid.key(format!("forge-lfo{n}-scalars")));
    } else {
        body = body.child(scalars.key(format!("forge-lfo{n}-scalars")));
    }
    body
}

fn scalars_into_rows(tiles: Vec<El>, per_row: usize) -> Vec<El> {
    let mut rows = Vec::new();
    let mut current = row().gap(ROTARY_CONTROL_FLOW_SPACING);
    let mut count = 0;
    for tile in tiles {
        if count == per_row {
            rows.push(current);
            current = row().gap(ROTARY_CONTROL_FLOW_SPACING);
            count = 0;
        }
        current = current.child(tile);
        count += 1;
    }
    if count > 0 {
        rows.push(current);
    }
    rows
}
