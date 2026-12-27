//! A single 34-point row, including review. Keep destructive actions at the
//! trailing edge and let only the readout scroll on very narrow split views.
use super::{END, MAX_TAKE_BARS, MAX_TAKE_NOTES, PPQ, Progress, Studio, TICKS_PER_BAR};
use crate::Palette;
use rune::{El, Tx, el};
use std::time::Duration;

pub(crate) fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!(
        "{:02}:{:02}.{}",
        seconds / 60,
        seconds % 60,
        elapsed.subsec_millis() / 100
    )
}

impl Progress<'_> {
    /// One-based position in this take, independent of project placement or playback.
    pub(crate) fn take_bar_beat(self) -> (i64, i64) {
        bar_beat(self.ticks, self.recording)
    }
}

fn bar_beat(ticks: i64, recording: bool) -> (i64, i64) {
    // Review shows the last occupied beat of the half-open recording interval.
    // The UI may also draw the live limit just before auto-stop runs.
    let tick = ticks
        .saturating_sub(i64::from(!recording))
        .clamp(0, END - 1);
    (tick / TICKS_PER_BAR + 1, tick % TICKS_PER_BAR / PPQ + 1)
}

pub(crate) fn strip(s: &Studio, p: &Palette, w: f32) -> El {
    let u = p.scale;
    let mut row = el()
        .key("arrange-tools")
        .role("group")
        .label("Instrument take")
        .size(w, crate::timeline_tools::strip_height(s, u))
        .fill(p.panel);
    let Some(take) = s.performance_take.progress() else {
        return row;
    };
    let live = take.recording;
    let compact = w < 840. * u;
    let primary = if compact && live {
        64.
    } else if compact {
        78.
    } else {
        100.
    };
    let secondary = if compact { 60. } else { 80. };
    let edit = !live
        && w >= 540. * u
        && crate::timeline_tools::sounds_visible(s)
        && s.performance_take
            .0
            .as_ref()
            .is_some_and(|t| t.target.track_selected(s));
    let edit_width = if compact { 88. } else { 110. };
    let keep_width = primary + if edit { edit_width + 4. } else { 0. };
    let retake_x = keep_width + if compact { 14. } else { 20. };
    let buttons = if live {
        primary + 6. + secondary
    } else {
        retake_x + secondary * 2. + 6.
    };
    let available = (w / u - buttons - 16.).max(0.);
    let info = readout(s, p, take, available.max(400.));
    row = row.child(if available < 400. {
        rune::row()
            .size(available * u, 34. * u)
            .scroll_x()
            .child(info.min_w(400. * u))
    } else {
        info
    });

    // Guard both the mounted callback and the keyed pointer path. A release
    // after auto-stop or a retake must never commit or discard another pass.
    let session = s.session_id;
    let generation = s.performance_take.1;
    let current = move |s: &Studio| {
        session == s.session_id
            && generation == s.performance_take.1
            && s.performance_take.active()
            && live == s.performance_take.recording()
    };
    let mut actions = el()
        .key(format!("midi-actions-{session}-{generation}-{live}"))
        .size(buttons * u, 28. * u)
        .absolute((available + 8.) * u, 3. * u);
    let action = if live {
        p.control(
            "arrange-midi-stop",
            if compact { "Stop" } else { "Stop take" },
            primary,
            true,
            |_| {},
        )
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if current(s) {
                super::stop_for_review(s, tx);
            }
        })
        .fill(p.tokens.danger)
        .preserve_focus_on_press(true)
        .label("Stop MIDI recording and review the take")
        .help("Space ends held notes and opens review before adding a MIDI clip.")
    } else {
        p.control("arrange-midi-keep", "Keep MIDI", primary, true, move |s| {
            if current(s) {
                super::keep(s);
            }
        })
        .label(format!("Keep editable MIDI on track {}", take.destination))
        .help(format!(
            "Place an editable clip at {} · Undo removes the take",
            crate::record::location(take.start)
        ))
    };
    let action = action.press_on_return().absolute(0., 0.);
    if edit {
        let keep = el()
            .key("take-keep-actions")
            .role("group")
            .label("Add this MIDI clip")
            .size(keep_width * u, 28. * u)
            .absolute(0., 0.)
            .child(action);
        actions = actions.child(
            keep.child(
                p.control("take-keep-edit", "Keep & edit", edit_width, false, |_| {})
                    .border(1., p.accent)
                    .press_on_return()
                    .label(format!(
                        "Keep MIDI on track {} and open the piano roll",
                        take.destination
                    ))
                    .help("Add the MIDI clip and open its piano roll below the arrangement")
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if current(s) && crate::timeline_tools::sounds_visible(s) {
                            super::keep(s);
                            if !s.performance_take.active() {
                                crate::bottom::select(s, crate::layout::BottomTab::Editor);
                                tx.instant();
                                tx.focus_when_shown("notes-grid", true);
                            }
                        }
                    })
                    .absolute((primary + 4.) * u, 0.),
            ),
        );
    } else {
        actions = actions.child(action);
    }
    if !live {
        actions = actions.child(
            el().size(u, 20. * u)
                .fill(p.grid)
                .absolute((keep_width + retake_x) * 0.5 * u, 4. * u)
                .a11y_hidden(),
        );
        actions = actions.child(
            p.control("arrange-midi-retake", "Retake", secondary, false, |_| {})
                .label(format!("Replace the pending take on track {} and record again", take.destination))
                .help("Discard these notes and start again on the same track at the original position")
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if current(s) {
                        super::retake(s, tx);
                    }
                })
                .press_on_return()
                .absolute(retake_x * u, 0.),
        );
    }
    row.child(
        actions.child(
            p.control("take-cancel", "Discard", secondary, false, move |s| {
                if current(s) {
                    super::cancel(s);
                }
            })
            .label("Discard the uncommitted MIDI take")
            .help("Remove these notes without creating a clip. This cannot be undone.")
            .press_on_return()
            .absolute((buttons - secondary) * u, 0.),
        ),
    )
}

fn readout(s: &Studio, p: &Palette, take: Progress<'_>, width: f32) -> El {
    let u = p.scale;
    let live = take.recording;
    let color = if live { p.tokens.danger } else { p.accent };
    let compact = width < 724.;
    let state = match (live, compact) {
        (true, false) => "Recording MIDI",
        (true, true) => "REC MIDI",
        (false, false) => "MIDI review",
        (false, true) => "REVIEW",
    };
    let badge = if compact { 66. } else { 108. };
    let stacked = width < 480.;
    let clock_w = if compact { 60. } else { 76. };
    let meter = if stacked { 72. } else { 128. };
    let counts = if compact { 68. } else { 80. };
    let target = format!("Track {}", take.destination);
    let left = badge + 18.;
    let target_cap = if width >= 900. { 214. } else { 176. };
    let target_w = (width - left - clock_w - meter - counts - 8.).min(target_cap);
    let location = crate::record::location(take.start);
    let placement = if target_w >= 168. {
        format!("Take starts: {location}")
    } else {
        format!("Start: {location}")
    };
    let mut x = left + target_w + 8.;
    let time = clock(take.elapsed);
    let (bar, beat) = take.take_bar_beat();
    let bars = format!("Bar {bar} / {MAX_TAKE_BARS}");
    let notes = if take.notes == 1 {
        "1 note".into()
    } else {
        format!("{} notes", take.notes)
    };
    let mut info = el()
        .size(width * u, 34. * u)
        .role("group")
        .label(format!(
            "{state} · {target} · {placement} · Take elapsed {time} · {bars} · Beat {beat} · {notes}"
        ))
        .child(
            el().size(badge * u, 22. * u)
                .fill(color.alpha(0.14))
                .radius(4. * u)
                .center()
                .child(
                    p.label(state, 12., 750., color)
                        .key("arrange-midi-state")
                        .role("status"),
                )
                .absolute(8. * u, 6. * u),
        )
        .child(
            p.label(&target, 13., 700., p.ink)
                .key("arrange-midi-target")
                .w(target_w * u)
                .truncate_middle()
                .help(format!("MIDI destination: {target} · {placement}"))
                .absolute(left * u, 1. * u),
        )
        .child(
            p.label(&placement, 12., 550., p.dim)
                .key("arrange-midi-detail")
                .w(target_w * u)
                .max_lines(1)
                .truncate()
                .help(format!("Clip start in the project: {location}"))
                .absolute(left * u, 18. * u),
        )
        .child(
            p.label(&time, 13., 700., color)
                .key("arrange-midi-clock")
                .help("Take length on the app clock, independent of audio playback")
                .absolute(x * u, 1. * u),
        )
        .child(
            p.label(if live { "Elapsed" } else { "Length" }, 12., 550., p.dim)
                .key("arrange-midi-clock-label")
                .absolute(x * u, 18. * u),
        );
    x += clock_w;
    let rail = (meter - 12.) * u;
    let (bar_y, beat_x, beat_y, rail_y) = if stacked {
        (0., x, 15., 30.)
    } else {
        (4., x + 70., 4., 24.)
    };
    info = info
        .child(
            p.label(bars, 12., 600., p.ink)
                .key("arrange-midi-bars")
                .help(format!(
                    "Bar within this take · Recording stops after {MAX_TAKE_BARS} bars"
                ))
                .absolute(x * u, bar_y * u),
        )
        .child(
            p.label(format!("Beat {beat}"), 12., 700., color)
                .key("arrange-midi-beat")
                .help("Beat within this take, independent of the project playhead")
                .absolute(beat_x * u, beat_y * u),
        )
        .child(
            el().key("arrange-midi-progress")
                .size(rail, 3. * u)
                .fill(p.grid)
                .child(
                    el().size(rail * take.ticks as f32 / END as f32, 3. * u)
                        .fill(color),
                )
                .absolute(x * u, rail_y * u),
        );
    x += meter;
    info = info.child(
        p.label(notes, 12., 650., p.ink)
            .key("arrange-midi-notes")
            .help(format!(
                "Recorded notes including held keys · Limit {MAX_TAKE_NOTES}"
            ))
            .absolute(x * u, 10. * u),
    );
    x += counts;
    // Keep the destination and time visible before reserving space for hints.
    if width - x >= 160. {
        let (hint, detail, ink) = if !s
            .performance_take
            .0
            .as_ref()
            .is_some_and(|t| t.target.same_snapshot(s))
        {
            ("Project changed", "Cannot keep this take", p.tokens.warning)
        } else if s
            .song
            .doc()
            .tracks()
            .get(s.track)
            .is_none_or(|t| t.id() != take.track)
        {
            (
                "Select the original track",
                "to keep this take",
                p.tokens.warning,
            )
        } else if s.lost {
            (
                "Reconnect audio output",
                "to keep this take",
                p.tokens.warning,
            )
        } else if super::playback(s) {
            ("Stop playback", "to keep this take", p.tokens.warning)
        } else if live && take.notes >= MAX_TAKE_NOTES {
            ("Note limit reached", "Stop now", p.tokens.warning)
        } else if live {
            let input = match (
                crate::timeline_tools::sounds_visible(s),
                crate::midiin::monitoring(s),
            ) {
                (true, true) => "Input: A–K + MIDI",
                (true, false) => "Input: A–K keys",
                (false, true) => "Input: Keys + MIDI",
                (false, false) => "Input: Instrument keys",
            };
            let hint = if take.notes == 0 {
                "Play a key to add notes"
            } else {
                "Space to review"
            };
            (hint, input, p.dim)
        } else {
            ("Keep MIDI adds a clip", "Retake starts over", p.dim)
        };
        for (key, text, y) in [
            ("arrange-midi-hint", hint, 2.),
            ("arrange-midi-hint-detail", detail, 18.),
        ] {
            info = info.child(
                p.label(text, 12., 550., ink)
                    .key(key)
                    .w((width - x) * u)
                    .max_lines(1)
                    .truncate()
                    .help(format!("{hint} · {detail}"))
                    .absolute(x * u, y * u),
            );
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_clock_advances_on_live_beats_and_freezes_on_the_last_recorded_beat() {
        assert_eq!(bar_beat(0, true), (1, 1));
        assert_eq!(bar_beat(959, true), (1, 1));
        assert_eq!(bar_beat(960, true), (1, 2));
        assert_eq!(bar_beat(960, false), (1, 1));
        assert_eq!(bar_beat(3_840, true), (2, 1));
        assert_eq!(bar_beat(3_840, false), (1, 4));
        assert_eq!(bar_beat(3_841, false), (2, 1));
    }

    #[test]
    fn take_clock_bounds_and_ui_tenths_are_independent() {
        assert_eq!(bar_beat(0, false), (1, 1));
        assert_eq!(bar_beat(61_440, true), (16, 4));
        assert_eq!(bar_beat(61_440, false), (16, 4));
        assert_eq!(clock(Duration::from_millis(59_999)), "00:59.9");
        assert_eq!(clock(Duration::from_secs(60)), "01:00.0");
    }
}
