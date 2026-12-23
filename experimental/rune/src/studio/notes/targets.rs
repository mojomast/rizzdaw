//! A precise timing bar and its coarser attack-cell fallback must perform
//! identical edits, even for a sustain whose attack is outside the viewport.
use super::{
    BAR, Controller, Drag, RollTarget, Studio, Viewport, apply_delta, batch, current, roll_scale,
    select, selected_note_index,
};
use rizz_core::Clip;
use rizz_engine::music::pattern::Scale;
use rizzdaw_rune::controller::{Grid, MidiTransform};
use rune::{El, Phase, Tx};
use std::sync::Arc;

pub(super) fn bind(
    element: El,
    clip: &Arc<Clip>,
    grid: &Grid,
    i: usize,
    vp: Viewport,
    cell_w: f32,
    row_h: f32,
    root: u8,
    mode: Scale,
) -> El {
    let target = RollTarget::Note(i);
    let source = clip.clone();
    let element = element.on_press(move |s: &mut Studio, tx: &mut Tx| {
        if s.project_path.active()
            || !s.notes.pointer.accepts_press(tx, target)
            || current(s).is_none_or(|c| !Arc::ptr_eq(c, &source))
        {
            return;
        }
        s.notes.window = Some(vp);
        if tx.mods().shift {
            batch::toggle(s, &source, i);
        } else {
            select(s, i);
        }
        tx.instant();
    });
    let source = clip.clone();
    let element = element.on_secondary_press(move |s: &mut Studio, _, tx| {
        if s.project_path.active() || current(s).is_none_or(|c| !Arc::ptr_eq(c, &source)) {
            return;
        }
        s.run(|ctl| ctl.remove_note(&source, i));
        tx.instant();
    });
    let source = clip.clone();
    let n = grid.notes[i];
    let step = grid.step;
    let length = grid.bars * BAR;
    element.on_drag(move |s: &mut Studio, d, tx| {
        if !s.notes.pointer.accepts(d) {
            return;
        }
        tx.instant();
        if d.cancelled()
            || s.project_path.active()
            || current(s).is_none_or(|c| !Arc::ptr_eq(c, &source))
        {
            s.notes.drag = None;
            return;
        }
        if d.phase == Phase::Down {
            s.notes.drag = Some(Drag {
                source: Arc::downgrade(&source),
                index: i,
                group: if s.notes.batch.contains(selected_note_index(s, &source), i) {
                    batch::indices(s, &source)
                } else {
                    vec![i]
                },
                delta: MidiTransform::default(),
            });
        }
        let Some(mut drag) = s.notes.drag.take().filter(|drag| {
            drag.index == i
                && drag
                    .source
                    .upgrade()
                    .is_some_and(|c| Arc::ptr_eq(&c, &source))
        }) else {
            return;
        };
        // Move relative to the original attack, preserving any off-grid
        // offset. Only commit once the pointer lifts.
        let limit = (length / step) as f32;
        let delta = (d.dx / cell_w).round().clamp(-limit, limit) as i64 * step;
        let grouped = drag.group.len() > 1;
        if d.press_mods().shift {
            drag.delta.length = if grouped {
                delta
            } else {
                delta.clamp(1 - n.duration, length - n.start - n.duration)
            };
        } else {
            let row_delta = (-d.dy / row_h).round().clamp(-128., 128.) as i16;
            drag.delta.ticks = if grouped {
                delta
            } else {
                delta.clamp(-n.start, length - n.duration - n.start)
            };
            if grouped {
                let mut semitones = row_delta;
                if s.notes.lock {
                    if row_delta == 0 || !roll_scale::in_scale(root, mode, n.key) {
                        semitones = 0;
                    } else {
                        let raw = (i16::from(n.key) + row_delta).clamp(0, 127) as u8;
                        let target = roll_scale::place(root, mode, raw, true);
                        let candidate = i16::from(target) - i16::from(n.key);
                        let fits = Controller::midi_grid(&source).ok().is_some_and(|grid| {
                            drag.group.iter().all(|&index| {
                                grid.notes.get(index).is_some_and(|note| {
                                    let key = i16::from(note.key) + candidate;
                                    (0..=127).contains(&key)
                                        && roll_scale::in_scale(root, mode, key as u8)
                                })
                            })
                        });
                        semitones = if fits { candidate } else { 0 };
                    }
                }
                drag.delta.semitones = semitones;
            } else {
                let raw = (i16::from(n.key) + row_delta).clamp(0, 127) as u8;
                let target = if s.notes.lock && row_delta != 0 {
                    roll_scale::place(root, mode, raw, true)
                } else {
                    raw
                };
                drag.delta.semitones = i16::from(target) - i16::from(n.key);
            }
        }
        if d.phase != Phase::Up {
            s.notes.drag = Some(drag);
            return;
        }
        // Dense grids can fit a step inside the click slop. Leave a click
        // (especially Shift-toggle) to the matching note's on_press.
        if d.dx.abs() <= 4. && d.dy.abs() <= 4. {
            s.notes.pointer.released = Some(target);
            return;
        }
        let change = drag.delta;
        if (change.ticks, change.length, change.semitones) == (0, 0, 0) {
            return;
        }
        if grouped {
            batch::transform(s, &source, &drag.group, i, change);
        } else if !s.notes.batch.multiple()
            || !s.notes.batch.contains(selected_note_index(s, &source), i)
        {
            apply_delta(s, &source, i, n, length, change);
        }
    })
}
