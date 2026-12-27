//! Local cut history shared by Arrange and the kit. Placed audio uses project undo.
use super::{Binding, Draft, Palette, Source, Studio, clamp_cut};
use crate::sampler::{frame_count, native_time, stop};
use rizz_media::DecodedBuffer;
use rune::{El, Key, el};
use std::{collections::VecDeque, sync::Arc};

pub(super) struct History {
    owner: Binding,
    after: Draft,
    previous: VecDeque<Draft>,
}

impl History {
    fn matches(&self, s: &Studio, draft: Draft) -> bool {
        self.after == draft && self.owner.same_source(s).is_some()
    }
}

/// Call once per accepted gesture. During a drag the displayed cut may
/// already be at `after`, or the pointer may have returned to the origin.
pub(in crate::sampler) fn commit(s: &mut Studio, binding: &Binding, before: Draft, after: Draft) {
    if before == after {
        s.sampler.cuts = before;
        return;
    }
    let prior = before.filter(|(src, _)| *src == binding.source);
    if prior == after {
        return;
    }
    stop(s);
    let keep = s
        .sampler
        .wave
        .history
        .as_ref()
        .is_some_and(|h| h.matches(s, before));
    let wave = &mut s.sampler.wave;
    wave.proposal = None;
    if !keep {
        wave.history = None;
    }
    let history = wave.history.get_or_insert_with(|| History {
        owner: binding.clone(),
        after,
        previous: VecDeque::new(),
    });
    if history.previous.len() == 32 {
        history.previous.pop_front();
    }
    history.previous.push_back(prior);
    history.after = after;
    s.sampler.cuts = after;
}

pub fn dragging(s: &Studio) -> bool {
    s.sampler.wave.gesture.is_some()
        || s.sampler.loops.dragging()
        || s.sampler.control_drag.is_some()
        || s.edit.file_drop.is_some()
}

pub fn busy(s: &Studio) -> bool {
    dragging(s) || s.sampler.wave.reviewing(s)
}

fn can_undo(s: &Studio) -> bool {
    !busy(s)
        && s.sampler
            .wave
            .history
            .as_ref()
            .is_some_and(|h| !h.previous.is_empty() && h.matches(s, s.sampler.cuts))
}

pub fn undo_button(
    s: &Studio,
    p: &Palette,
    source: Source,
    audio: &Arc<DecodedBuffer>,
    short: bool,
) -> El {
    // Shrinking the dock can hide the review toolbar midway through Detect.
    if short
        && let Some(proposal) = s
            .sampler
            .wave
            .proposal
            .as_ref()
            .filter(|p| p.current(s).is_some())
    {
        let proposal = proposal.clone();
        return p
            .control(
                "inline-sampler-dismiss",
                "Keep cuts",
                80.,
                false,
                move |s| proposal.act(s, super::Review::Cancel),
            )
            .help("Discard the detection preview and keep your current cuts")
            .press_on_return();
    }
    let owner = Binding::capture(s, source, audio);
    let before = s.sampler.cuts;
    let key = if s.page == super::Page::Sampler {
        "sampler-undo"
    } else {
        "inline-sampler-undo"
    };
    p.control_tx(key, "Undo cut", 80., false, move |s, tx| {
        if tx.key_repeat() || owner.current(s).is_none() || s.sampler.cuts != before || !can_undo(s) {
            return;
        }
        stop(s);
        s.sampler.wave.proposal = None;
        if let Some(history) = &mut s.sampler.wave.history
            && let Some(previous) = history.previous.pop_back()
        {
            history.after = previous;
            s.sampler.cuts = previous;
        }
    })
    .help("Restore the last cut edit, including a reset or accepted detection. Placed audio stays unchanged.")
    .press_on_return()
    .disabled(!can_undo(s))
}

pub fn edges(
    mut panel: El,
    s: &Studio,
    p: &Palette,
    source: Source,
    audio: &Arc<DecodedBuffer>,
    y: f32,
    kit: bool,
) -> El {
    let u = p.scale;
    let pad = s.sampler.pad;
    let cuts = s.sampler.boundaries(source);
    let before = s.sampler.cuts;
    let nudge = s.sampler.nudge;
    let disabled = busy(s);
    let rate = audio.sample_rate();
    for (k, name) in ["Start", "End"].into_iter().enumerate() {
        let key = match (kit, k) {
            (true, 0) => "sampler-start",
            (true, _) => "sampler-end",
            (false, 0) => "inline-sampler-start",
            _ => "inline-sampler-end",
        };
        let owner = Binding::capture(s, source, audio);
        let binding = owner.clone();
        let edge = pad + k;
        let frame = cuts[edge];
        let time = native_time(frame, rate);
        let lo = clamp_cut(&cuts, source.frames, edge, 0);
        let hi = clamp_cut(&cuts, source.frames, edge, source.frames);
        let edit = move |s: &mut Studio, target: usize| {
            let target = target.clamp(lo, hi);
            if target == frame
                || s.sampler.pad != pad
                || s.sampler.cuts != before
                || busy(s)
                || owner.current(s).is_none()
            {
                return;
            }
            let mut next = cuts;
            next[edge] = target;
            commit(s, &owner, before, Some((source, next)));
        };
        let active = s.sampler.wave.edge() == Some(edge);
        let held = active
            && s.sampler
                .wave
                .gesture
                .as_ref()
                .is_some_and(|g| g.field.is_some());
        let width = if kit { 176. } else { 86. } * u;
        let ink = if active { p.accent } else { p.ink };
        let scope = if binding.ticks.is_some() && !kit {
            "range"
        } else {
            "clip"
        };
        let detail = format!(
            "Pad {:02} {name} from {scope} start: {time}, native frame {frame} at {rate} Hz{}",
            pad + 1,
            if k == 1 { " (exclusive)" } else { "" }
        );
        let step = edit.clone();
        let set = edit.clone();
        let limit = edit.clone();
        let keyboard = edit.clone();
        let field = el()
            .key(key)
            .size(width, 28. * u)
            .radius(4. * u)
            .fill(if held { p.bg.mix(p.accent, 0.14) } else { p.bg })
            .hover_fill(p.bg.mix(p.accent, 0.09))
            .cursor(rune::Cursor::ResizeEw)
            .role("slider")
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .label(format!("Pad {:02} {name}", pad + 1))
            .a11y_value(detail)
            .range_value(frame as f64, lo as f64, hi as f64)
            .range_step(1.)
            .help(format!(
                "Drag to trim. Shift-drag for fine control. Escape cancels. Arrows: 1 frame. Shift + arrows: {nudge} frames. Home / End: limits."
            ))
            .on_drag(move |s: &mut Studio, d, tx| {
                if d.phase == rune::Phase::Down {
                    if busy(s) || s.sampler.pad != pad || s.sampler.cuts != before
                        || binding.current(s).is_none()
                    {
                        return;
                    }
                    tx.focus(key, true);
                    let position = (frame - lo) as f64 / (hi - lo).max(1) as f64;
                    s.sampler.wave.gesture = Some(super::Gesture {
                        binding: binding.clone(),
                        before,
                        last: before,
                        edge: Some(edge),
                        width: d.w,
                        field: Some((pad, crate::precision::Drag::new(position, 180.))),
                    });
                } else {
                    super::finish_drag(s, d, tx.mods().shift);
                }
                tx.instant();
            })
            .on_key_preview(move |s: &mut Studio, ev, tx| {
                if ev.mods.ctrl || ev.mods.cmd || ev.mods.alt || ev.mods.logo {
                    return false;
                }
                let delta = if ev.mods.shift { nudge } else { 1 };
                let target = match ev.key {
                    Key::Left | Key::Down => frame.saturating_sub(delta),
                    Key::Right | Key::Up => frame.saturating_add(delta),
                    Key::Home => lo,
                    Key::End => hi,
                    _ => return false,
                };
                keyboard(s, target);
                tx.instant();
                true
            })
            .on_step(move |s: &mut Studio, d, tx| {
                step(s, frame.saturating_add_signed(d as isize));
                tx.instant();
            })
            .on_step_limit(move |s: &mut Studio, high, tx| {
                limit(s, if high { hi } else { lo });
                tx.instant();
            })
            .on_set_value(move |s: &mut Studio, n, tx| {
                if n.is_finite() {
                    set(s, n.round() as usize);
                    tx.instant();
                }
            })
            // Keep pointer capture alive across a live preview rebuild.
            .disabled(disabled && !held);
        let ratio = (frame - lo) as f32 / (hi - lo).max(1) as f32;
        if kit {
            let x = (20. + k as f32 * 188.) * u;
            let track = width - 126. * u;
            panel = panel.child(
                field
                    .child(
                        p.label(format!("{name} {time}"), 12., 650., ink)
                            .key(format!("sampler-cut-time-{k}"))
                            .w(112. * u)
                            .truncate()
                            .absolute(6. * u, -u),
                    )
                    .child(
                        p.label(frame_count(frame), 11., 600., p.dim)
                            .key(format!("sampler-cut-frames-{k}"))
                            .w(112. * u)
                            .truncate()
                            .absolute(6. * u, 13. * u),
                    )
                    .child(
                        el().size(track, 3. * u)
                            .fill(p.grid)
                            .absolute(118. * u, 13. * u),
                    )
                    .child(
                        el().size(5. * u, 11. * u)
                            .fill(p.accent)
                            .absolute(118. * u + ratio * (track - 5. * u), 9. * u),
                    )
                    .absolute(x, y),
            );
            continue;
        }
        let x = 8. + k as f32 * 154.;
        let field = field
            .center()
            .child(p.label(format!("{name} {frame}"), 11., 650., ink))
            .child(
                el().size(width * ratio, 2. * u)
                    .fill(p.accent)
                    .absolute(0., 26. * u),
            );
        let button = |forward: bool, sign: &str, dx: f32| {
            let change = edit.clone();
            let target = if forward {
                frame.saturating_add(nudge)
            } else {
                frame.saturating_sub(nudge)
            };
            p.control_tx(
                &format!("inline-sampler-cut-{k}-{forward}"),
                sign,
                28.,
                false,
                move |s, tx| {
                    change(s, target);
                    tx.instant();
                },
            )
            .label(format!("{name} {sign} {nudge} frames"))
            .help("Drag the frame value to trim or use arrows for single frames")
            .press_on_return()
            .disabled(disabled)
            .absolute((x + dx) * u, y)
        };
        panel = panel
            .child(button(false, "−", 0.))
            .child(field.absolute((x + 31.) * u, y))
            .child(button(true, "+", 120.));
    }
    panel
}
