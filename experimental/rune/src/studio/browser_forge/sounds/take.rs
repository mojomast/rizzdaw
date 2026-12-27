//! Record and review share the original destination. No preset audition
//! actions are mounted until this take has been kept or discarded.
use super::{Palette, Studio, held_notes, perform, playable};
use crate::{midiin, performance_take::Progress, typing};
use rizz_vm::forge::keybed::{KEYBED_MINIMUM_WIDTH, keybed_frame};
use rune::{El, Phase, Shape, canvas, el};

pub(super) fn view(s: &Studio, p: &Palette, w: f32, h: f32, take: Progress<'_>) -> El {
    let u = p.scale;
    let wide = w >= 540. * u;
    let ink = if take.recording {
        p.tokens.danger
    } else {
        p.accent
    };
    let state = if take.recording {
        "Recording MIDI"
    } else {
        "MIDI review"
    };
    let title = format!("{state} · Track {}", take.destination);
    let heading = if wide {
        title.clone()
    } else {
        let short = if take.recording { "REC" } else { "Review" };
        format!("{short} · {}", take.destination)
    };
    let mut panel = el()
        .key("sounds")
        .size(w, h)
        .fill(p.panel)
        .role("group")
        .label(title)
        .child(
            p.label(heading, if wide { 18. } else { 13. }, 700., ink)
                .key("sounds-destination")
                .w((w - if wide { 168. } else { 80. } * u).max(u))
                .truncate()
                .absolute(12. * u, 10. * u),
        );
    let current = playable(s).filter(|t| t.id() == take.track);
    if let Some(track) = current
        && take.recording
    {
        let width = if wide { 132. } else { 54. };
        panel = panel.child(perform(p, track, width).absolute(w - (width + 12.) * u, 8. * u));
    } else if !take.recording && wide {
        panel = panel.child(
            p.label("Pending MIDI clip", 13., 650., p.dim)
                .key("take-review-pending")
                .help("The project changes only when you keep this take")
                .absolute(w - 132. * u, 14. * u),
        );
    }
    let output = if s.lost {
        "Output lost"
    } else if s.null {
        "Output off"
    } else {
        "Output on"
    };
    let message = if current.is_none() {
        "Return to the recording track".to_owned()
    } else if take.recording {
        held_notes(s).unwrap_or_else(|| "Play A–K or tap a key".to_owned())
    } else if s.lost {
        "Reconnect audio output to keep this take".to_owned()
    } else if wide {
        "Keep MIDI adds a clip · Keep & edit also opens its piano roll".to_owned()
    } else {
        "Keep MIDI adds a clip".to_owned()
    };
    panel = panel.child(
        p.label(format!("{output} · {message}"), 13., 550., p.ink)
            .key("sounds-status")
            .w((w - 24. * u).max(u))
            .truncate()
            .absolute(12. * u, 40. * u),
    );
    let width = (w - 24. * u).max(u);
    let height = (h - 72. * u).max(u);
    let mut field = el()
        .key("take-instrument")
        .size(width, height)
        .absolute(12. * u, 62. * u);
    if !take.recording || current.is_none() {
        let bar = rizz_core::time::TICKS_PER_BAR;
        let (last_bar, beat) = take.take_bar_beat();
        let bars = last_bar as usize;
        let guide = wide && height >= 66. * u;
        let left = if guide { 36. * u } else { 0. };
        let top = if guide { 16. * u } else { 0. };
        let beat_width = (width - left) / (bars * 4) as f32;
        let scale = (width - left) / (last_bar * bar) as f32;
        let recorded = (take.ticks as f32 * scale).clamp(0., width - left);
        let mut roll = Shape::new().rect([0., 0., width, height], p.bg);
        // Keep the grid aligned to whole bars, including any unrecorded tail.
        if recorded > 0. {
            roll = roll.rect([left, top, recorded, height - top], p.bg.mix(ink, 0.07));
        }
        for i in 0..bars * 4 {
            let x = left + beat_width * i as f32;
            roll = roll.rect(
                [x, top, u, height - top],
                if i % 4 == 0 { p.dim } else { p.grid },
            );
        }
        let (mut low, mut high) = (60u8, 72u8);
        s.performance_take.for_each_gate(take.ticks, |key, _, _| {
            low = low.min(key);
            high = high.max(key);
        });
        let row = (height - top) / f32::from(high - low + 1);
        s.performance_take
            .for_each_gate(take.ticks, |key, on, off| {
                roll = std::mem::take(&mut roll).rect(
                    [
                        left + on as f32 * scale,
                        top + f32::from(high - key) * row,
                        ((off - on) as f32 * scale).max(u),
                        (row - u).max(u),
                    ],
                    ink,
                );
            });
        field = field.child(
            canvas(roll.view_box(width, height))
                .key("take-review-notes")
                .size(width, height)
                .label(format!(
                    "{} notes · Take bar {bars} · Beat {beat}",
                    take.notes
                )),
        );
        if !take.recording {
            field = field.child(
                el().key("take-review-end")
                    .size(u, height - top)
                    .fill(ink)
                    .absolute((left + recorded).min(width - u), top)
                    .help("End of the recorded take"),
            );
        }
        if guide {
            for i in 0..bars {
                field = field.child(
                    p.label((i + 1).to_string(), 11., 650., p.dim)
                        .absolute(left + beat_width * 4. * i as f32, 0.),
                );
            }
            for pitch in [high, low] {
                let y = if pitch == high { top } else { height - 15. * u };
                field = field.child(
                    p.label(super::note_name(pitch), 11., 650., p.dim)
                        .absolute(3. * u, y),
                );
            }
        }
        return panel.child(field);
    }
    let Ok(frame) = keybed_frame(KEYBED_MINIMUM_WIDTH, 300., 4) else {
        return panel;
    };
    let session = s.session_id;
    let generation = s.performance_take.generation();
    let target = take.track;
    let sx = width / frame.keyboard_bounds.width;
    let sy = height / frame.keyboard_bounds.height;
    for key in frame.white_keys.iter().chain(&frame.black_keys) {
        let pitch = key.key;
        let Some(&letter) = b"AWSEDFTGYHUJK".get(usize::from(pitch.wrapping_sub(60))) else {
            continue;
        };
        let letter = char::from(letter);
        let note = super::note_name(pitch);
        let (held, pedal) = midiin::key_state(s, pitch);
        let down = held || typing::held_pitch(s, pitch) || typing::pointer_pitch(s) == Some(pitch);
        let (fill, text) =
            crate::forge::keybed::face::colors(p.panel, p.accent, key.black, down, pedal);
        let b = key.bounds;
        let kh = b.height * sy;
        let mut cell = el()
            .key(format!("take-key-{pitch}"))
            .label(format!("{note} · {letter}"))
            .a11y_value(if down {
                "Held"
            } else if pedal {
                "Sustained"
            } else {
                "Released"
            })
            .absolute(b.x * sx, 0.)
            .size((b.width * sx - u).max(u), kh)
            .fill(fill)
            .radius(4. * u)
            .hover_fill(fill.mix(p.accent, 0.24))
            .preserve_focus_on_press(true)
            .on_drag(move |s: &mut Studio, d, tx| {
                if s.session_id != session || s.performance_take.generation() != generation {
                    return;
                }
                if d.cancelled() || d.phase == Phase::Up {
                    typing::take_pointer(s, pitch, false, tx);
                } else if d.phase == Phase::Down
                    && s.song
                        .doc()
                        .tracks()
                        .get(s.track)
                        .is_some_and(|t| t.id() == target)
                {
                    typing::take_pointer(s, pitch, true, tx);
                }
                tx.instant();
            });
        if down && kh >= 26. * u {
            // An independent mark distinguishes held keys from hover and pedal.
            cell = cell.child(
                el().key(format!("take-held-{pitch}"))
                    .size(7. * u, 7. * u)
                    .radius(3.5 * u)
                    .fill(text)
                    .absolute((b.width * sx - 8. * u) / 2., kh - 26. * u)
                    .a11y_hidden(),
            );
        }
        if kh >= 19. * u {
            let title = if b.width * sx >= 66. * u {
                format!("{letter}   {note}")
            } else {
                letter.to_string()
            };
            cell = cell.child(
                p.label(title, 12., 650., text)
                    .absolute(5. * u, kh - 18. * u),
            );
        }
        field = field.child(cell);
    }
    panel.child(field)
}
