//! Cohesive oscillator source section: the shared host-neutral contract
//! rendered with Rune chrome. Copy, focus order, preview frames and lane
//! geometry come from `rizz_vm::forge::oscillator`; layout flow, pixels,
//! input routing and scrolling stay host-owned here.
use super::super::Studio;
use super::controls::{Cursor, ScalarCapture, tile};
use super::dock::Dock;
use super::{cohesive, edit};
use rizz_dsp::forge::params::{DESCRIPTORS, Descriptor};
use rizz_vm::forge::control::ROTARY_CONTROL_FLOW_SPACING;
use rizz_vm::forge::oscillator::{
    OSCILLATOR_SECTION_CHOICE_HEIGHT, OSCILLATOR_SECTION_COMPACT_WIDTH, OSCILLATOR_SECTION_SPACING,
    oscillator_section_required_height, oscillator_section_view,
};
use rizz_vm::forge::{Draft, Target};
use rizzdaw_rune::design::{CAPTION, LABEL, Tokens};
use rune::{El, Phase, Shape, canvas, col, el, row, text};

/// Deep-editor group indexes 1..=2 are oscillators 1..=2, matching the
/// canonical section ordering the pager already uses.
pub(super) fn oscillator_number(section: usize) -> Option<usize> {
    (1..=2).contains(&section).then_some(section)
}

/// Height the sound page must allocate for the cohesive section at this
/// width, including the pager navigation row the host adds above the
/// canonical section content.
pub(super) fn required_height(width: f32) -> f32 {
    let compact = width < OSCILLATOR_SECTION_COMPACT_WIDTH;
    28. + 6. + oscillator_section_required_height(compact)
}

fn descriptor(key: &str) -> Option<&'static Descriptor> {
    DESCRIPTORS.iter().find(|d| d.key == key)
}

fn static_key(key: &str) -> &'static str {
    match key {
        "osc1.table" => "osc1.table",
        "osc1.warp.mode" => "osc1.warp.mode",
        "osc1.pos" => "osc1.pos",
        "osc2.table" => "osc2.table",
        "osc2.warp.mode" => "osc2.warp.mode",
        "osc2.pos" => "osc2.pos",
        _ => "osc1.pos",
    }
}

/// The canonical frame waveform at the current table position, bipolar like
/// the source the musician hears. Horizontal drag sweeps the frame position
/// through one canonical scalar transaction — the preview is a direct
/// affordance, not a keyboard stop, because position has a precise lane.
fn waveform_strip(
    view: &rizz_vm::forge::oscillator::OscillatorPreviewView,
    target: Target,
    n: usize,
    t: Tokens,
) -> El {
    let width = view.bounds.width;
    let height = view.bounds.height;
    let mut shape = Shape::new().rect([0., 0., width, height], t.text.alpha(0.16));
    shape = shape.rect([0., height * 0.5 - 0.5, width, 1.], t.text.alpha(0.4));
    if view.samples.len() >= 2 {
        let last = view.samples.len() - 1;
        let points: Vec<[f32; 2]> = view
            .samples
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                [
                    i as f32 / last as f32 * width,
                    height * 0.5 - v.clamp(-1., 1.) * height * 0.46,
                ]
            })
            .collect();
        shape = shape.stroke(points, 1.6, t.accent);
    }
    let pos_key = static_key(&view.direct_key);
    let mut out = el()
        .size(width, height)
        .key(format!("forge-osc{n}-waveform"))
        .label(view.accessibility_label.clone())
        .child(
            canvas(shape.view_box(width, height))
                .size(width, height)
                .a11y_hidden(),
        );
    if view.direct_manipulation_enabled {
        out = out
            .help(view.accessibility_help.clone())
            .cursor(rune::Cursor::Grab)
            .on_drag(move |s: &mut Studio, d, tx| {
                match d.phase {
                    Phase::Down => {
                        s.forge.controls.transaction = s
                            .forge
                            .editor
                            .as_ref()
                            .filter(|e| e.writable(s, target))
                            .and_then(|e| ScalarCapture::begin(&e.draft, pos_key));
                    }
                    Phase::Move => {
                        let Some(mut transaction) = s.forge.controls.transaction.take() else {
                            return;
                        };
                        // Sweeping the full strip width is one full table pass.
                        let delta = d.dx / width.max(1.);
                        let delta = if delta.is_finite() { delta } else { 0. } as f64;
                        let position = (transaction.baseline_normalized() + delta).clamp(0., 1.);
                        let mut stale = false;
                        edit(s, target, |draft| {
                            match transaction.change(
                                draft,
                                rizz_vm::forge::control::Gesture::SetPosition(position),
                            ) {
                                Ok(_) => Ok(()),
                                Err(e) => {
                                    stale = true;
                                    Err(e)
                                }
                            }
                        });
                        if !stale {
                            s.forge.controls.transaction = Some(transaction);
                        }
                    }
                    Phase::Up => {
                        if let Some(transaction) = s.forge.controls.transaction.take() {
                            let cancelled = d.cancelled();
                            edit(s, target, move |draft| transaction.finish(draft, cancelled));
                            tx.instant();
                        }
                    }
                }
            });
    } else {
        out = out.help(view.accessibility_help.clone());
    }
    out
}

/// The canonical unison lane display: per-lane tuning and stereo spread from
/// base patch values before time-varying modulation. Presentation only — a
/// readout, never an input surface — so it takes no keyboard stop; the tuning
/// lanes carry the editing. Positive tuning is upward.
fn stack_display(
    view: &rizz_vm::forge::oscillator::OscillatorStackView,
    n: usize,
    t: Tokens,
) -> El {
    let width = view.bounds.width;
    let height = view.bounds.height;
    let ox = view.bounds.x;
    let oy = view.bounds.y;
    let px = view.plot_bounds.x - ox;
    let py = view.plot_bounds.y - oy;
    let pw = view.plot_bounds.width;
    let ph = view.plot_bounds.height;
    let mut shape = Shape::new().rect([px, py, pw, ph], t.text.alpha(0.10));
    // Centre crosshair: zero tuning horizontal, centre pan vertical.
    shape = shape.rect([px, py + ph * 0.5 - 0.5, pw, 1.], t.text.alpha(0.28));
    shape = shape.rect([px + pw * 0.5 - 0.5, py, 1., ph], t.text.alpha(0.28));
    let mut out = el()
        .key(format!("forge-osc{n}-stack"))
        .size(width, height)
        .label(view.accessibility_label.clone())
        .help(view.accessibility_help.clone())
        .child(
            canvas(shape.view_box(width, height))
                .size(width, height)
                .absolute(0., 0.)
                .a11y_hidden(),
        )
        .child(
            text(format!("{} · {}", view.lane_count_text, view.axis_text))
                .font(CAPTION)
                .color(t.secondary)
                .max_lines(1)
                .key(format!("forge-osc{n}-stack-caption"))
                .absolute(2., 2.),
        );
    for lane in &view.lanes {
        let r = lane.radius;
        let alpha = 0.45 + 0.55 * lane.gain.clamp(0., 1.);
        out = out.child(
            el().size(r * 2., r * 2.)
                .radius(r)
                .fill(t.accent.alpha(alpha))
                .absolute(lane.center.x - ox - r, lane.center.y - oy - r)
                .a11y_hidden(),
        );
    }
    out
}

/// The cohesive oscillator source section for oscillator `n`: table and warp
/// choice lanes, the frame waveform with position sweep, three primary
/// rotary lanes and six tuning lanes in canonical focus order.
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
    let compact = width < OSCILLATOR_SECTION_COMPACT_WIDTH;
    let height = oscillator_section_required_height(compact);
    let Ok(view) = oscillator_section_view(draft, n, width, height) else {
        return text("Oscillator section unavailable")
            .font(LABEL)
            .color(t.secondary)
            .key("forge-osc-error");
    };
    let state = &s.forge.controls;
    let target = draft.target();

    let lane_cursor = |index: usize| {
        enabled.then_some(Cursor {
            section: state.group,
            index,
            selected: index == state.anchor,
            active: true,
        })
    };

    let title = text(view.title.clone())
        .font(LABEL)
        .color(t.accent)
        .key(format!("forge-osc{n}-title"));
    let status = text(view.status_text.clone())
        .font(CAPTION)
        .color(t.secondary)
        .max_lines(1)
        .key(format!("forge-osc{n}-status"))
        .label(view.accessibility_status.clone());

    let choice_width = (width - 8.).max(0.) / 2.;
    let choice_lane = |cv: &rizz_vm::forge::oscillator::OscillatorChoiceView, order: usize| {
        row()
            .center_y()
            .gap(8.)
            .child(
                text(cv.caption.clone())
                    .font(CAPTION)
                    .color(t.secondary)
                    .w(64.),
            )
            .child(cohesive::choice_lane(
                target,
                static_key(&cv.key),
                cohesive::LaneText {
                    label: cv.accessibility_label.clone(),
                    value: cv.accessibility_value.clone(),
                    help: cv.accessibility_help.clone(),
                    value_text: cv.value.clone(),
                },
                lane_cursor(order - 1),
                t,
                dock,
            ))
            .size(choice_width, OSCILLATOR_SECTION_CHOICE_HEIGHT)
    };
    let choices = row()
        .gap(8.)
        .key(format!("forge-osc{n}-choices"))
        .child(choice_lane(&view.table, 1))
        .child(choice_lane(&view.warp_mode, 2));

    let strip = waveform_strip(&view.preview, target, n, t);

    let rotary = |cv: &rizz_vm::forge::oscillator::OscillatorScalarView| -> El {
        let Some(d) = descriptor(&cv.key) else {
            return el().key(format!("forge-osc-missing-{}", cv.key));
        };
        tile(
            draft,
            d,
            &cv.caption,
            t,
            (cv.bounds.width, cv.bounds.height),
            lane_cursor(cv.focus_order - 1),
            (state, dock),
        )
        .key(format!("forge-tile-{}", d.key))
    };

    let mut primary = row()
        .gap(ROTARY_CONTROL_FLOW_SPACING)
        .key(format!("forge-osc{n}-primary"));
    for cv in &view.primary_controls {
        primary = primary.child(rotary(cv));
    }
    // Canonical placement: expanded geometry places the lane display beside
    // the primary controls; compact geometry gives it the full width below
    // the tuning rows.
    if !compact {
        primary = primary.child(stack_display(&view.stack, n, t));
    }
    let tuning = if compact {
        let mut rows = col().gap(OSCILLATOR_SECTION_SPACING * 2.);
        for chunk in view.tuning_controls.chunks(3) {
            let mut line = row().gap(ROTARY_CONTROL_FLOW_SPACING);
            for cv in chunk {
                line = line.child(rotary(cv));
            }
            rows = rows.child(line);
        }
        rows.key(format!("forge-osc{n}-tuning"))
    } else {
        let mut line = row().gap(ROTARY_CONTROL_FLOW_SPACING);
        for cv in &view.tuning_controls {
            line = line.child(rotary(cv));
        }
        line.key(format!("forge-osc{n}-tuning"))
    };

    let section = col()
        .key(format!("forge-osc{n}"))
        .size(width, height)
        .gap(OSCILLATOR_SECTION_SPACING)
        .child(title)
        .child(status)
        .child(choices)
        .child(strip)
        .child(primary)
        .child(el().h(OSCILLATOR_SECTION_SPACING))
        .child(tuning);
    if compact {
        section.child(stack_display(&view.stack, n, t))
    } else {
        section
    }
}
