//! Paint only. The roll and velocity lane share absolute time divisions;
//! cell gutters belong to the pointer targets, never to the score.
use super::{BAR, Palette, Scale, degree_label, pitch, roll_scale};
use rizzdaw_rune::design::Accent;
use rune::{Color, El, Shape, canvas};

pub(super) fn selection() -> Color {
    Accent::Violet.color()
}

pub(super) fn selection_count(p: &Palette, x: f32, width: f32, caption: String) -> El {
    p.label(caption, 11., 600., selection())
        .key("notes-selection-count")
        .size(width, 16. * p.scale)
        .truncate()
        .absolute(x, 25. * p.scale)
}

#[derive(Clone, Copy)]
pub(super) struct Divisions {
    pub base: i64,
    pub step: i64,
    pub count: i64,
    pub cell_w: f32,
}

impl Divisions {
    pub fn lines(self, mut shape: Shape, p: &Palette, height: f32) -> Shape {
        let u = p.scale;
        // Keep the metric accents neutral so violet always means selection.
        // Work from source ticks: a pointer zoom may start mid-beat.
        let bar = p.grid.mix(p.dim, 0.34);
        let beat = p.grid.mix(p.dim, 0.07);
        for col in 0..self.count {
            let tick = self.base + col * self.step;
            let (weight, color) = if tick % BAR == 0 {
                (2., bar)
            } else if tick % (BAR / 4) == 0 {
                (1., beat)
            } else if tick % (BAR / 8) == 0 && self.cell_w >= 6. * u {
                (1., p.grid.alpha(0.62))
            } else if self.cell_w >= 8. * u {
                (1., p.grid.alpha(0.28))
            } else {
                continue;
            };
            shape = shape.rect([col as f32 * self.cell_w, 0., weight * u, height], color);
        }
        shape
    }
}

/// One key and one uninterrupted band per mapped pitch, including when
/// folded. The dark part of a sharp stops short of the natural key fronts.
pub(super) fn rows(
    mut panel: El,
    p: &Palette,
    map: roll_scale::Map,
    pitches: &[u8],
    selected: &[bool; 128],
    [top, row_h, width]: [f32; 3],
) -> (El, Shape) {
    let u = p.scale;
    let height = row_h * f32::from(map.rows);
    let label_h = 18. * u;
    let mut label_bottom = height;
    let mut labels = Vec::new();
    let mut bands = Shape::new().rect([0., 0., width, height], p.panel);
    let mut keys = Shape::new();
    let key_w = 64. * u;
    let natural = p.dim.mix(p.ink, 0.32);
    let front = if map.mode == Scale::Chromatic {
        28.
    } else {
        12.
    } * u;
    let is_anchor = |key: u8| {
        if map.fold {
            key % 12 == map.root % 12
        } else {
            key.is_multiple_of(12)
        }
    };
    for (row, &key) in pitches.iter().enumerate() {
        let y = (usize::from(map.rows) - 1 - row) as f32 * row_h;
        let sharp = matches!(key % 12, 1 | 3 | 6 | 8 | 10);
        let anchor = is_anchor(key);
        let active = selected[usize::from(key)];
        let mut band = if sharp { p.panel } else { p.tokens.raised };
        if map.mode != Scale::Chromatic && map.in_scale(key) {
            let tonic = key % 12 == map.root % 12;
            band = band.mix(p.accent, if tonic { 0.048 } else { 0.014 });
        }
        if active {
            // Trace the key without competing with the note's solid fill.
            band = band.mix(selection(), 0.045);
        }
        bands = bands.rect([0., y, width, row_h], band);
        if anchor || row_h >= 8. * u {
            let line = if anchor { p.grid } else { p.bg.alpha(0.55) };
            bands = bands.rect([0., y + row_h - u, width, u], line);
        }

        let face = if active {
            selection()
        } else if anchor {
            p.accent
        } else {
            natural
        };
        let h = row_h - (row_h * 0.15).min(u);
        let body = if active {
            p.panel.mix(selection(), 0.10)
        } else if sharp {
            p.bg
        } else {
            p.tokens.raised
        };
        keys = keys.rect([0., y, key_w, h], body);
        if sharp {
            keys = keys
                .rect([key_w - front, y, front, row_h], natural)
                .rect([key_w - front, y, front * 0.68, row_h], p.bg);
        }
        if !sharp || active || anchor {
            let w = if sharp { front * 0.68 } else { front };
            keys = keys.rect([key_w - front, y, w, h], face);
        }
        if active || anchor {
            keys = keys.rect([0., y, 2. * u, h], face);
        }

        if row_h < label_h && !anchor && !active {
            continue;
        }
        let label_y = (y + (row_h - label_h) / 2.).clamp(0., height - label_h);
        if label_y + label_h > label_bottom + 0.01 {
            continue;
        }
        // Rows arrive from the bottom up. Reserve the next octave label
        // before using spare space for the selected pitch.
        if row_h < label_h
            && !anchor
            && let Some(next) = pitches[row + 1..].iter().position(|&k| is_anchor(k))
        {
            let next_y = (y - (next + 1) as f32 * row_h + (row_h - label_h) / 2.).max(0.);
            if next_y + label_h > label_y {
                continue;
            }
        }
        label_bottom = label_y;
        let degree = degree_label(map.root, map.mode, key);
        let label_x = if degree.is_some() { 23. } else { 6. } * u;
        if let Some(degree) = degree {
            let color = if degree == "1" { p.accent } else { p.dim };
            labels.push(
                p.label(degree, 10., 650., color)
                    .key(format!("roll-degree-{key}"))
                    .size(20. * u, label_h)
                    .truncate()
                    .absolute(2. * u, top + label_y),
            );
        }
        let ink = if active || anchor { face } else { p.ink };
        labels.push(
            p.label(pitch(key), 12., 650., ink)
                .key(format!("roll-row-label-{key}"))
                .size(31. * u, label_h)
                .truncate()
                .absolute(label_x, top + label_y),
        );
    }
    let keybed = canvas(keys.view_box(key_w, height))
        .key("roll-keybed")
        .size(key_w, height)
        .absolute(2. * u, top)
        .a11y_hidden();
    panel = panel.child(keybed);
    for label in labels {
        panel = panel.child(label);
    }
    (panel, bands)
}

fn intensity(p: &Palette, velocity: u8, active: bool) -> Color {
    let hue = if active { selection() } else { p.accent };
    let amount = 0.44 + 0.56 * f32::from(velocity) / 127.;
    p.panel.mix(hue, amount)
}

pub(super) struct Block {
    pub index: usize,
    pub rect: [f32; 4],
    pub velocity: u8,
    pub selection: Option<[f32; 4]>,
    pub outside: bool,
    pub played: bool,
    pub attack: bool,
}

impl Block {
    pub fn paint(&self, mut shape: Shape, p: &Palette) -> Shape {
        let [x, y, w, h] = self.rect;
        let u = p.scale;
        let color = if self.outside {
            p.tokens.danger
        } else {
            intensity(p, self.velocity, self.selection.is_some())
        };
        let alpha = if self.played { 1. } else { 0.38 };
        let fill = color.alpha(alpha);
        if let Some(bounds) = self.selection {
            // This frame survives pointer selection and focus leaving the
            // grid. Keep a coloured core even on a very short retrigger.
            let [x, y, w, h] = bounds;
            let rim = u.min(w * 0.25).min(h * 0.2);
            let inner = [x + rim, y + rim, w - 2. * rim, h - 2. * rim];
            return shape.rect(bounds, p.ink.alpha(alpha)).rect(inner, fill);
        }
        if w < 4. * u || h < 3. * u {
            shape = shape.rect(self.rect, fill);
        } else {
            shape = shape.rounded_rect(self.rect, u, fill);
        }
        // A leading edge separates repeated notes without shortening them.
        // A clipped sustain entering from the left has no new attack.
        if self.attack && w >= 4. * u {
            shape = shape.rect([x, y, u, h], p.bg.alpha(alpha * 0.8));
        }
        if h >= 5. * u {
            let edge = color.mix(p.ink, 0.32);
            shape = shape.rect([x, y, w, u.min(h * 0.5)], edge.alpha(alpha));
        }
        shape
    }
}

pub(super) fn stem(shape: Shape, p: &Palette, rect: [f32; 4], velocity: u8, active: bool) -> Shape {
    let [x, y, w, h] = rect;
    let body = intensity(p, velocity, active);
    let cap = if active { p.ink } else { p.accent };
    shape
        .rect(rect, body.alpha(if active { 0.9 } else { 0.48 }))
        .rect([x, y, w, h.min(2. * p.scale)], cap)
}

#[cfg(test)]
mod tests {
    use super::super::{
        Studio, current, selected_note_index,
        tests::{cell_key, key, studio_runtime_sized},
        visible_rows,
    };
    use crate::{AppSpec, Controller, Page, Score, performance_take, studio_input, view};
    use rizzdaw_cli::Staging;
    use rizzdaw_rune::controller::monitor::Input;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn rect(rt: &Runtime<Studio>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing mounted {key}"))
            .rect
    }

    fn note_rect(rt: &Runtime<Studio>, index: usize) -> [f32; 4] {
        let id = current(&rt.state).unwrap().id();
        let revision = rt.state.song.ctl.document_revision();
        rect(rt, &format!("notes-bar-{id}-{revision}-{index}"))
    }

    fn settle(rt: &mut Runtime<Studio>) {
        // Dispatch queued input, finish layout motion, then sample a fresh frame.
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
    }

    fn select_at(rt: &mut Runtime<Studio>, x: f32, y: f32) {
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        settle(rt);
    }

    #[test]
    fn painted_layers_follow_the_hit_grid_at_each_height() -> anyhow::Result<()> {
        for (w, h) in [(640., 133.), (760., 300.), (1024., 425.), (1440., 749.)] {
            let mut rt = studio_runtime_sized(w, h)?;
            rt.frame(0.);
            let grid = rect(&rt, "notes-grid");
            assert_eq!(rect(&rt, "roll-grid-lines"), grid);
            assert_eq!(rect(&rt, "notes-timing"), grid);
            let keys = rect(&rt, "roll-keybed");
            assert_eq!([keys[1], keys[3]], [grid[1], grid[3]]);
            assert!(keys[0] + keys[2] <= grid[0]);
            if h > 230. {
                let plot = rect(&rt, "roll-velocity-plot");
                assert_eq!(plot, rect(&rt, "notes-velocity-lane"));
                assert_eq!([plot[0], plot[2]], [grid[0], grid[2]]);
            }
        }
        Ok(())
    }

    #[test]
    fn zoomed_block_selects_through_its_label_and_previews_brush_velocity() -> anyhow::Result<()> {
        let mut rt = studio_runtime_sized(1108., 620.)?;
        rt.state.notes.pitch_rows = Some(12);
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        for bars in [2, 1] {
            rt.click("notes-zoom-in");
            settle(&mut rt);
            let view = rt.state.notes.window.unwrap();
            assert_eq!((view.start(), view.zoom), (0, bars));
        }
        let caption = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("roll-note-label-0"))
                .unwrap()
                .text
                .unwrap()
        };
        assert_eq!(caption(&rt), "E4  87");
        // Check the settled hit target against Night Market's E4, ticks
        // 240..600 of the first 3840-tick bar, then the caption against it.
        let [left, _, width, _] = rect(&rt, "notes-grid");
        let [start, row, length, height] = note_rect(&rt, 0);
        assert_eq!(start, left + width * 240. / 3840.);
        assert_eq!(start + length, left + width * 600. / 3840.);
        let [x, y, w, h] = rect(&rt, "roll-note-label-0");
        assert!(
            w > 0. && x >= start && x + w <= start + length,
            "{x} + {w} outside {start} + {length}"
        );
        assert!(h > 0. && y >= row && y + h <= row + height);
        select_at(&mut rt, x + w / 2., y + h / 2.);
        let clip = current(&rt.state).unwrap();
        assert_eq!(selected_note_index(&rt.state, clip), Some(0));
        let [lane, top, span, height] = rect(&rt, "notes-velocity-lane");
        assert_eq!([lane, span], [left, width]);
        rt.pointer_down(lane + span * 360. / 3840., top + height * 0.25);
        rt.frame(0.016);
        assert_eq!(caption(&rt), "E4  95");
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    fn command(rt: &mut Runtime<Studio>, key: char) {
        command_with(rt, key, Mods::default());
    }

    fn command_with(rt: &mut Runtime<Studio>, key: char, extra: Mods) {
        let event = KeyEvent {
            key: Key::Command(key),
            mods: extra
                | Mods::CMD
                | if cfg!(target_os = "macos") {
                    Mods::LOGO
                } else {
                    Mods::CTRL
                },
        };
        rt.key(event.clone());
        rt.key_up(event);
        settle(rt);
    }

    fn take_studio(docked: bool) -> anyhow::Result<(Staging, Studio, rizz_core::TrackId)> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Take.rizz"))?;
        let mut song = Score::load(&path, true)?;
        if docked {
            for _ in 0..5 {
                song.ctl.add_live_forge_track("Ballast")?;
            }
        }
        let track = song.ctl.add_live_forge_track("Gold Finch")?;
        song.reindex();
        let mut s = Studio::new(song);
        s.paths.local = dir.path().join("profile");
        s.ui_zoom = 1.;
        s.layout.bottom_open = false;
        s.select_track(s.song.doc().tracks().len() - 1);
        assert!(s.null);
        Ok((dir, s, track))
    }

    fn kept_take(
        size: (f32, f32),
        pitches: [u8; 3],
        docked: bool,
    ) -> anyhow::Result<(Staging, Runtime<Studio>)> {
        kept_take_with_height(size, pitches, docked, None)
    }

    fn kept_take_with_height(
        size: (f32, f32),
        [held, lower, upper]: [u8; 3],
        docked: bool,
        height: Option<f32>,
    ) -> anyhow::Result<(Staging, Runtime<Studio>)> {
        let (dir, mut s, track) = take_studio(docked)?;
        if let Some(height) = height {
            s.layout.bottom_height_editor = height;
            s.first = 0;
        }
        let mut rt = studio_input(AppSpec::without_init("Studio", size, view), s)
            .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        assert_eq!(before.tempo().get(), 120.);
        rt.click("arrange-midi-take");
        rt.frame(0.016);
        assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);

        // Timestamp a held key and two simultaneous voices 3 bars + 120 ticks
        // later. The delay from Record to the first attack can vary.
        let first = Instant::now();
        for (micros, pitch) in [(0, held), (6_062_500, lower), (6_062_500, upper)] {
            let event = Input::NoteOn {
                sample: 0,
                channel: 0,
                pitch,
                note_id: i32::from(pitch),
                velocity: 96. / 127.,
            };
            let at = first + Duration::from_micros(micros);
            performance_take::accept(&mut rt.state, track, at, &[event]);
        }
        performance_take::accept(
            &mut rt.state,
            track,
            first + Duration::from_micros(6_312_500),
            &[Input::AllNotesOff { sample: 0 }],
        );
        rt.click("arrange-midi-stop");
        settle(&mut rt);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click(if docked {
            "take-keep-edit"
        } else {
            "arrange-midi-keep"
        });
        settle(&mut rt);
        assert!(!rt.state.performance_take.active(), "{}", rt.state.notice);
        if docked {
            assert!(rt.state.page == Page::Arrange && rt.find("arrangement").is_some());
            assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
        } else {
            command(&mut rt, '5');
            assert!(rt.state.page == Page::Notes, "{}", rt.state.notice);
        }
        Ok((dir, rt))
    }

    #[test]
    fn kept_take_fits_both_pitch_edges_until_manual_navigation() -> anyhow::Result<()> {
        for size in [(1024., 576.), (1440., 900.)] {
            // Both extremes arrive in bar four, after the opening E4.
            let (_dir, mut rt) = kept_take(size, [64, 60, 72], false)?;
            let kept = rt.state.song.doc().clone();
            let text = |rt: &Runtime<Studio>, key: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .and_then(|e| e.text)
                    .unwrap()
            };
            assert_eq!(text(&rt, "notes-pitch-range"), "A#3–D5");
            assert_eq!(visible_rows(&rt.state), 17);
            let [_, top, _, height] = rect(&rt, "notes-grid");
            for (index, key, label) in [(1, 60, "C4"), (2, 72, "C5")] {
                assert_eq!(text(&rt, &format!("roll-row-label-{key}")), label);
                let [x, y, w, h] = note_rect(&rt, index);
                let [_, row, _, cell_h] = rect(&rt, &cell_key(&rt.state, key, 0));
                assert!(y >= row && y + h <= row + cell_h);
                assert!(y > top + height * 0.1 && y + h < top + height * 0.9);
                select_at(&mut rt, x + w / 2., y + h / 2.);
                assert_eq!(
                    selected_note_index(&rt.state, current(&rt.state).unwrap()),
                    Some(index)
                );
                assert_eq!(note_rect(&rt, index), [x, y, w, h]);
            }

            rt.click("notes-down");
            settle(&mut rt);
            assert_eq!(text(&rt, "notes-pitch-range"), "A#2–D4");
            rt.click("notes-pitch-out");
            settle(&mut rt);
            assert_eq!(visible_rows(&rt.state), 29);
            let manual = rt.state.notes.window.unwrap();
            rt.click("notes-zoom-in");
            settle(&mut rt);
            let after = rt.state.notes.window.unwrap();
            assert_eq!(
                (after.low, after.zoom, visible_rows(&rt.state)),
                (manual.low, 2, 29)
            );
            assert!(Arc::ptr_eq(&kept, rt.state.song.doc()));

            rt.click("notes-new");
            settle(&mut rt);
            let empty = Controller::midi_grid(current(&rt.state).unwrap())?;
            assert!(empty.notes.is_empty());
            assert_eq!(text(&rt, "notes-pitch-range"), "C4–B6");
        }
        Ok(())
    }

    #[test]
    fn kept_four_bar_take_move_velocity_and_undo_inline() -> anyhow::Result<()> {
        for size in [(1024., 576.), (1440., 900.)] {
            let (_dir, mut rt) = kept_take(size, [60, 64, 67], false)?;
            let kept = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let clip = current(&rt.state).unwrap();
            let grid = Controller::midi_grid(clip)?;
            assert_eq!((clip.start().get(), clip.end().get()), (0, 15_360));
            assert_eq!((grid.bars, grid.step, grid.notes.len()), (4, 240, 3));
            let mut expected = grid.notes;
            assert_eq!(expected[1].start - expected[0].start, 11_640);
            assert_eq!(expected[1].start, expected[2].start);
            assert_eq!(
                (expected[1].key, expected[1].duration, expected[1].velocity),
                (64, 480, 96)
            );
            let primary = |s: &Studio| selected_note_index(s, current(s).unwrap());
            let [attack, row, w, h] = note_rect(&rt, 1);
            let (x, y) = (attack + w * 0.75, row + h * 0.5);
            select_at(&mut rt, x, y);
            assert_eq!(primary(&rt.state), Some(1));
            assert!(Arc::ptr_eq(&kept, rt.state.song.doc()));

            // Drag the sustain one sixteenth later, preserving the played offset.
            let dx = rect(&rt, "notes-grid")[2] / 64.;
            rt.pointer_down(x, y);
            rt.frame(0.016);
            rt.pointer_move(x + dx, y);
            rt.frame(0.016);
            assert!(Arc::ptr_eq(&kept, rt.state.song.doc()));
            rt.pointer_up(x + dx, y);
            settle(&mut rt);
            expected[1].start += 240;
            assert_eq!(
                Controller::midi_grid(current(&rt.state).unwrap())?.notes,
                expected
            );
            assert!((note_rect(&rt, 1)[0] - attack - dx).abs() < 1.);
            assert_eq!(primary(&rt.state), Some(1));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            let moved = rt.state.song.doc().clone();

            // Only the moved attack belongs to this brush column.
            let [left, top, width, height] = rect(&rt, "notes-velocity-lane");
            let x = left + (expected[1].start / 240) as f32 * dx + dx / 2.;
            assert_eq!(width, 64. * dx);
            rt.pointer_down(x, top + height * 0.25);
            rt.frame(0.016);
            rt.pointer_move(x, top + height * 0.75);
            rt.frame(0.016);
            assert!(Arc::ptr_eq(&moved, rt.state.song.doc()));
            #[cfg(feature = "workspace-experimental")]
            assert!(rt.elements().iter().any(|e| !e.exiting
                && e.key.as_deref() == Some("roll-velocity-value")
                && e.text.as_deref() == Some("32")));
            rt.pointer_up(x, top + height * 0.75);
            rt.frame(0.016);
            expected[1].velocity = 32;
            assert_eq!(
                Controller::midi_grid(current(&rt.state).unwrap())?.notes,
                expected
            );
            assert_eq!(primary(&rt.state), Some(1));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);

            for snapshot in [&moved, &kept] {
                command(&mut rt, 'z');
                assert!(Arc::ptr_eq(snapshot, rt.state.song.doc()));
                assert!(rt.state.page == Page::Notes && rt.find("notes-grid").is_some());
            }
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        }
        Ok(())
    }

    #[test]
    fn docked_correction_fits_all_23_attacks_until_manual_scroll() -> anyhow::Result<()> {
        for size in [(1024., 576.), (1440., 900.)] {
            let (_dir, mut s, track) = take_studio(true)?;
            // A four-bar take with fixed off-grid attacks. Both pitch extremes
            // arrive after the first E4, so fitting just its octave loses C5.
            let notes = (0..23)
                .map(|i| rizzdaw_rune::controller::MidiNote {
                    start: 135 + i * 600,
                    duration: 360,
                    key: match i {
                        5 => 60,
                        19 => 72,
                        _ => 64,
                    },
                    velocity: 96,
                })
                .collect();
            let id = s.song.ctl.record_midi(track, 0, notes)?;
            s.song.reindex();
            s.select_clip(s.track, 0);
            s.layout.bottom_open = true;
            s.layout.float_editor = false;
            s.layout.bottom_tab = crate::layout::BottomTab::Editor;
            s.layout.set_bottom_tab_height(s.layout.bottom_tab, 420.);
            let mut rt = studio_input(AppSpec::without_init("Studio", size, view), s)
                .headless_runtime(size, Env::new(true, 1.));
            rt.window_focus(true);
            settle(&mut rt);
            rt.update(|_, tx| tx.focus("notes-grid", true));
            settle(&mut rt);
            assert_eq!(current(&rt.state).unwrap().id(), id);
            assert!(rt.find("arrangement").is_some());
            let grid = rect(&rt, "notes-grid");
            let [left, top, width, height] = grid;
            let ruler = rect(&rt, "notes-ruler-14400");
            assert!(ruler[1] + ruler[3] <= top && top + height <= size.1);
            let before = rt.state.song.doc().clone();
            for i in [5, 19, 0] {
                let [x, y, w, h] = note_rect(&rt, i);
                select_at(&mut rt, x + w / 2., y + h / 2.);
                assert_eq!(
                    selected_note_index(&rt.state, current(&rt.state).unwrap()),
                    Some(i)
                );
            }
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            let raise = KeyEvent {
                key: Key::Up,
                mods: Mods::SHIFT,
            };
            rt.key(raise.clone());
            rt.key_up(raise);
            settle(&mut rt);
            assert_eq!(rect(&rt, "notes-grid"), grid);
            let elements = rt.elements();
            let live = |key: &str| {
                elements
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key} at {size:?}"))
            };
            assert_eq!(live("roll-row-label-60").text.as_deref(), Some("C4"));
            assert_eq!(live("roll-row-label-72").text.as_deref(), Some("C5"));
            let selected_key = live("roll-row-label-65");
            assert_eq!(selected_key.text.as_deref(), Some("F4"));
            let [_, y, _, h] = selected_key.rect;
            let c5 = live("roll-row-label-72").rect;
            assert!(c5[1] + c5[3] <= y && y + h <= live("roll-row-label-60").rect[1]);
            let attack = note_rect(&rt, 0);
            assert!(y <= attack[1] && attack[1] + attack[3] <= y + h);
            // The first corrected note spans 135..495, crossing two cell
            // boundaries. Neither side of its frame is on the snapped grid.
            let frame = live("roll-note-selection");
            let [x, y, w, h] = frame.rect;
            assert!(!frame.focusable && h >= 6.);
            assert_eq!([x, w], [attack[0], attack[2]]);
            assert!((x - (left + width * 135. / 15360.)).abs() <= 1.);
            assert!((x + w - (left + width * 495. / 15360.)).abs() <= 1.);
            let row = rect(&rt, &cell_key(&rt.state, 65, 0));
            let below = rect(&rt, &cell_key(&rt.state, 64, 0));
            assert!(y >= row[1] && y + h <= below[1]);
            let summary = live("notes-selection-summary");
            let face = summary.text.as_deref().unwrap();
            if size.0 == 1024. {
                assert_eq!(face, "F4 · Vel 96 · 1.1 +135t");
                let count = live("notes-selection-count");
                assert_eq!(count.text.as_deref(), Some("1/23 selected"));
                let [x, y, w, h] = count.rect;
                assert!(!count.focusable && w >= 84. && h >= 16.);
                assert!(summary.rect[2] >= 164. && summary.rect[0] + summary.rect[2] <= x);
                assert_eq!(y, summary.rect[1]);
                assert!(y + h <= live("notes-up").rect[1]);
                assert!(x + w <= live("notes-snap-50").rect[0]);
            } else {
                assert_eq!(face, "F4 · Vel 96 · 1.1 +135t · 23 notes · 1 selected");
                assert!(rt.find("notes-selection-count").is_none());
            }
            assert!(summary.rect[2] >= 164. && summary.rect[1] + summary.rect[3] <= ruler[1]);
            for beat in 0..16 {
                let label = live(&format!("notes-ruler-{}", beat * 960));
                let expected = format!("{}.{}", beat / 4 + 1, beat % 4 + 1);
                assert_eq!(label.text.as_deref(), Some(expected.as_str()));
                let x = left + width * beat as f32 / 16. + 3.;
                assert!((label.rect[0] - x).abs() <= 1. && !label.focusable);
            }
            let revision = rt.state.song.ctl.document_revision();
            for i in 0..23 {
                let [x, y, w, h] = live(&format!("notes-bar-{id}-{revision}-{i}")).rect;
                assert!(w > 0. && h >= 3. && x >= left && x + w <= left + width);
                assert!(y > top && y + h < top + height, "attack {i} at {size:?}");
            }
            let corrected = rt.state.song.doc().clone();
            for target in ["notes-toolbar", "notes-grid"] {
                rt.update(move |_, tx| tx.focus(target, true));
                settle(&mut rt);
                assert_eq!(rt.presented_focus_key(), Some(target));
                assert_eq!(rect(&rt, "roll-note-selection"), frame.rect);
                assert_eq!(note_rect(&rt, 0), attack);
            }
            let positions: Vec<_> = (0..23).map(|i| note_rect(&rt, i)).collect();
            let title = rect(&rt, "notes-clip-title");
            let snap = rect(&rt, "notes-snap-50");
            let [vx, vy, vw, vh] = rect(&rt, "notes-set-velocity");
            assert!(vx + vw <= rect(&rt, "notes-import")[0]);
            select_at(&mut rt, vx + vw / 2., vy + vh / 2.);
            assert_eq!(rt.presented_focus_key(), Some("notes-velocity-entry"));
            let [x, y, w, h] = rect(&rt, "notes-velocity-entry");
            assert!(x >= vx && x + w <= vx + vw && y >= vy && y + h <= vy + vh);
            rt.paste("1");
            settle(&mut rt);
            assert_eq!(rect(&rt, "notes-grid"), grid);
            assert_eq!(rect(&rt, "notes-ruler-14400"), ruler);
            assert_eq!(rect(&rt, "notes-clip-title"), title);
            assert_eq!(rect(&rt, "notes-snap-50"), snap);
            assert_eq!(rect(&rt, "roll-note-selection"), frame.rect);
            for (i, &bounds) in positions.iter().enumerate() {
                assert_eq!(
                    note_rect(&rt, i),
                    bounds,
                    "velocity preview moved attack {i}"
                );
            }
            key(&mut rt, Key::Escape);
            settle(&mut rt);
            assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
            assert!(rt.find("notes-velocity-entry").is_none());
            assert!(Arc::ptr_eq(&corrected, rt.state.song.doc()));
            rt.click("notes-down");
            settle(&mut rt);
            assert!(rt.find("roll-row-label-72").is_none());
            rt.click("notes-up");
            settle(&mut rt);
            assert!(rt.find("roll-row-label-72").is_some());
            assert!(Arc::ptr_eq(&corrected, rt.state.song.doc()));
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_count_follows_group_and_single_selection_without_moving_focus() -> anyhow::Result<()>
    {
        let (_dir, mut rt) = kept_take((1024., 576.), [60, 64, 67], true)?;
        rt.update(|s, _| {
            s.layout
                .set_bottom_tab_height(crate::layout::BottomTab::Editor, 420.)
        });
        settle(&mut rt);
        let before = rt.state.song.doc().clone();
        let grid = rect(&rt, "notes-grid");
        let snap = |rt: &Runtime<Studio>| rect(rt, "notes-snap-50");
        let count = |rt: &Runtime<Studio>| {
            let mut counts = rt
                .elements()
                .into_iter()
                .filter(|e| !e.exiting && e.key.as_deref() == Some("notes-selection-count"));
            let label = counts.next().expect("visible selection count");
            assert!(!label.focusable && counts.next().is_none());
            assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
            assert_eq!(rect(rt, "notes-grid"), grid);
            label.text.unwrap()
        };
        key(&mut rt, Key::Home);
        settle(&mut rt);
        assert_eq!(count(&rt), "1/3 selected");
        let first_snap = snap(&rt);
        command(&mut rt, 'a');
        assert_eq!(count(&rt), "3 selected");
        let [x, y, w, h] = rect(&rt, "notes-selection-count");
        let ramp = rect(&rt, "notes-ramp-velocity");
        let harmony = rect(&rt, "notes-harmony");
        assert!(x >= ramp[0] + ramp[2] && x + w <= first_snap[0]);
        assert!(y >= harmony[1] + harmony[3] && y + h <= rect(&rt, "notes-up")[1]);
        key(&mut rt, Key::End);
        settle(&mut rt);
        assert_eq!(count(&rt), "1/3 selected");
        assert_eq!(snap(&rt), first_snap);
        assert!(rt.find("notes-harmony").is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn short_roll_note_controls_and_velocity_share_the_toolbar_stop() -> anyhow::Result<()> {
        for (w, h) in [(640., 133.), (1024., 229.)] {
            let mut rt = studio_runtime_sized(w, h)?;
            rt.window_focus(true);
            settle(&mut rt);
            let before = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            assert!(rt.find("notes-set-velocity").is_none());
            rt.click("notes-choose-1");
            settle(&mut rt);
            let clip = current(&rt.state).unwrap();
            assert_eq!(selected_note_index(&rt.state, clip), Some(0));
            let mut expected = Controller::midi_grid(clip)?.notes;
            assert_eq!(expected[0].velocity, 87);
            assert!(rt.elements().iter().any(|e| {
                !e.exiting
                    && e.key.as_deref() == Some("notes-set-velocity")
                    && !e.focusable
                    && e.label.as_deref().is_some_and(|label| label.contains("87"))
            }));
            assert_eq!(rt.presented_focus_key(), Some("notes-toolbar"));
            key(&mut rt, Key::Up);
            let tree = rt.accessibility_tree();
            let (_, toolbar) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
            assert_eq!(toolbar.author_id(), Some("notes-toolbar"));
            assert!(tree.nodes.iter().any(|(id, node)| {
                Some(*id) == toolbar.active_descendant()
                    && node.author_id() == Some("notes-set-velocity")
            }));
            key(&mut rt, Key::Enter);
            settle(&mut rt);
            assert_eq!(rt.presented_focus_key(), Some("notes-velocity-entry"));
            rt.paste("127");
            settle(&mut rt);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            key(&mut rt, Key::Enter);
            settle(&mut rt);
            assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
            expected[0].velocity = 127;
            assert_eq!(
                Controller::midi_grid(current(&rt.state).unwrap())?.notes,
                expected
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            rt.click("notes-choose-1");
            settle(&mut rt);
            assert_eq!(
                selected_note_index(&rt.state, current(&rt.state).unwrap()),
                Some(1)
            );
            rt.click("notes-choose-0");
            settle(&mut rt);
            key(&mut rt, Key::Down);
            assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
            assert_eq!(
                selected_note_index(&rt.state, current(&rt.state).unwrap()),
                Some(0)
            );
            assert!(rt.state.song.ctl.undo()?);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn docked_correction_keeps_pitch_velocity_and_beats_in_view() -> anyhow::Result<()> {
        for size in [(1024., 576.), (1440., 900.)] {
            let (_dir, mut rt) = kept_take(size, [60, 64, 67], true)?;
            // Match the review dock; the shorter window caps this at its splitter limit.
            rt.update(|s, _| {
                s.layout
                    .set_bottom_tab_height(crate::layout::BottomTab::Editor, 420.);
            });
            settle(&mut rt);
            let before = rt.state.song.doc().clone();
            let grid = rect(&rt, "notes-grid");
            let nav = rect(&rt, "notes-up");
            for tick in [0, 960, 3840, 14400] {
                let [x, y, w, h] = rect(&rt, &format!("notes-ruler-{tick}"));
                assert!(nav[1] + nav[3] <= y && y + h <= grid[1]);
                assert!(x >= grid[0] && x + w <= grid[0] + grid[2]);
            }
            for (action, pitch) in [(Key::Home, "C4"), (Key::Right, "E4")] {
                key(&mut rt, action);
                settle(&mut rt);
                let elements = rt.elements();
                let mut summaries = elements
                    .iter()
                    .filter(|e| !e.exiting && e.key.as_deref() == Some("notes-selection-summary"));
                let label = summaries.next().expect("selected note readout");
                assert!(summaries.next().is_none() && !label.focusable);
                let face = label.text.as_deref().unwrap();
                assert!(face.starts_with(&format!("{pitch} · Vel 96 · ")), "{face}");
                assert!(elements.iter().any(|e| {
                    !e.exiting
                        && e.key.as_deref() == Some("notes-grid")
                        && e.label.as_deref().is_some_and(|name| {
                            name.contains(&format!("Selected {pitch} at tick"))
                                && name.contains("velocity 96")
                        })
                }));
                let [x, y, w, h] = label.rect;
                let next = rect(&rt, "notes-clip-next");
                assert!(w >= 164. && h > 0. && y + h <= nav[1], "{size:?}");
                assert!(x >= next[0] + next[2] && x + w <= rect(&rt, "notes-snap-50")[0]);
                assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
                assert_eq!(rect(&rt, "notes-grid"), grid);
            }
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn docked_correction_keyboard_reaches_velocity_and_cancels() -> anyhow::Result<()> {
        // Editor content below the tab strip in the two review windows.
        for (w, h) in [(1024., 229.), (1440., 384.)] {
            let mut rt = studio_runtime_sized(w, h)?;
            rt.frame(0.);
            let before = rt.state.song.doc().clone();
            rt.update(|_, tx| tx.focus("notes-grid", true));
            settle(&mut rt);
            key(&mut rt, Key::Right);
            let check = |rt: &Runtime<Studio>| {
                assert!(rt.elements().iter().any(|e| {
                    !e.exiting
                        && e.key.as_deref() == Some("notes-selection-summary")
                        && e.text
                            .as_deref()
                            .is_some_and(|text| text.starts_with("E4 · Vel 87 · 1.1 +240t"))
                }));
            };
            check(&rt);
            rt.update(|s, tx| {
                s.notes.toolbar_cursor = Some("notes-snap-100".into());
                tx.focus("notes-toolbar", true);
            });
            settle(&mut rt);
            key(&mut rt, Key::Right);
            assert_eq!(
                rt.state.notes.toolbar_cursor.as_deref(),
                Some("notes-transforms")
            );
            key(&mut rt, Key::Enter);
            settle(&mut rt);
            key(&mut rt, Key::Home);
            key(&mut rt, Key::Enter);
            settle(&mut rt);
            assert!(rt.find("notes-transform-value").is_some());
            key(&mut rt, Key::Escape);
            settle(&mut rt);
            assert!(rt.find("notes-transform-panel").is_none());
            check(&rt);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn keep_and_edit_reveals_last_lane_after_the_keyboard_gives_way_to_a_taller_roll()
    -> anyhow::Result<()> {
        for size in [(1024., 576.), (1440., 900.)] {
            let (_dir, rt) = kept_take_with_height(size, [60, 64, 67], true, Some(420.))?;
            let track = rt.state.song.doc().tracks()[6].id();
            let [_, top, _, height] = rect(&rt, "arrangement");
            let [_, y, _, h] = rect(&rt, &format!("track-{track}"));
            assert!(y >= top && y + h <= top + height, "{size:?}");
            assert_eq!(rt.state.layout.bottom_height_editor, 420.);
        }
        Ok(())
    }

    #[test]
    fn keep_and_edit_corrects_one_attack_with_the_arrangement_still_mounted() -> anyhow::Result<()>
    {
        for size in [(1024., 576.), (1440., 900.)] {
            let (dir, mut rt) = kept_take(size, [60, 64, 67], true)?;
            let kept = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let track = kept.tracks()[rt.state.track].id();
            let clip = current(&rt.state).unwrap();
            let id = clip.id();
            let grid = Controller::midi_grid(clip)?;
            assert_eq!(grid.bars, 4);
            let mut expected = grid.notes;
            assert_eq!(expected.len(), 3);
            assert_eq!(expected[1].start, expected[2].start);
            assert_eq!((expected[1].key, expected[1].velocity), (64, 96));
            let assert_docked = |rt: &Runtime<Studio>| {
                assert!(rt.state.page == Page::Arrange);
                assert!(
                    rt.find(&format!("track-{track}")).is_some(),
                    "recorded track scrolled away at {size:?}"
                );
                for key in ["arrangement", "notes-grid"] {
                    let [_, _, w, h] = rect(rt, key);
                    assert!(w > 0. && h > 0., "{key} collapsed at {size:?}");
                }
                assert_eq!(current(&rt.state).unwrap().id(), id);
            };
            let [x, y, w, h] = note_rect(&rt, 1);
            select_at(&mut rt, x + w * 0.5, y + h * 0.5);
            assert_eq!(
                selected_note_index(&rt.state, current(&rt.state).unwrap()),
                Some(1)
            );
            let raise = KeyEvent {
                key: Key::Up,
                mods: Mods::SHIFT,
            };
            rt.key(raise.clone());
            rt.key_up(raise);
            settle(&mut rt);
            expected[1].key = 65;
            assert_eq!(
                Controller::midi_grid(current(&rt.state).unwrap())?.notes,
                expected
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            assert_docked(&rt);
            let raised = rt.state.song.doc().clone();

            // A column brush would also change the simultaneous G4.
            #[cfg(feature = "workspace-experimental")]
            {
                rt.click("notes-transforms");
                settle(&mut rt);
                rt.click("wui-ntb-selection-velocity-entry");
                settle(&mut rt);
                assert!(rt.find("notes-transform-value").is_some());
                rt.paste("106");
            }
            #[cfg(not(feature = "workspace-experimental"))]
            {
                // Classic dock: include the held C4 and accent only the second
                // selected onset. Leave the other voice out of the selection.
                let [x, y, w, h] = note_rect(&rt, 0);
                rt.physical_input(rune::PhysicalInput::Modifiers(Mods::SHIFT));
                rt.frame(0.016);
                select_at(&mut rt, x + w * 0.5, y + h * 0.5);
                rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
                rt.frame(0.016);
                command_with(&mut rt, 'h', Mods::SHIFT);
                assert!(rt.find("notes-accent-entry").is_some());
                rt.paste("2 +10");
            }
            rt.frame(0.016);
            assert_docked(&rt);
            assert!(Arc::ptr_eq(&raised, rt.state.song.doc()));
            key(&mut rt, Key::Enter);
            settle(&mut rt);
            expected[1].velocity = 106;
            assert_eq!(
                Controller::midi_grid(current(&rt.state).unwrap())?.notes,
                expected
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
            assert_docked(&rt);
            #[cfg(feature = "workspace-experimental")]
            assert!(rt.elements().iter().any(|e| {
                !e.exiting
                    && e.key.as_deref() == Some("notes-selection-summary")
                    && e.text
                        .as_deref()
                        .is_some_and(|text| text.starts_with("F4 · Vel 106"))
            }));
            let corrected = rt.state.song.doc().clone();

            for snapshot in [&raised, &kept] {
                command(&mut rt, 'z');
                assert!(Arc::ptr_eq(snapshot, rt.state.song.doc()));
                assert_docked(&rt);
            }
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            for snapshot in [&raised, &corrected] {
                command_with(&mut rt, 'z', Mods::SHIFT);
                assert!(Arc::ptr_eq(snapshot, rt.state.song.doc()));
                assert_docked(&rt);
            }
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);

            assert!(rt.state.song.ctl.undo_stack().is_dirty());
            let saved = dir.path().join("Corrected.rizz");
            command_with(&mut rt, 's', Mods::SHIFT);
            rt.resolve_file_dialog(Some(saved.clone())).unwrap();
            settle(&mut rt);
            assert!(
                !rt.state.song.ctl.undo_stack().is_dirty(),
                "{}",
                rt.state.notice
            );
            assert_docked(&rt);
            drop(rt);

            let reopened = Score::load(&saved, true)?;
            let clip = reopened
                .doc()
                .track(track)
                .unwrap()
                .clips()
                .iter()
                .find(|clip| clip.id() == id)
                .expect("reopened take");
            let grid = Controller::midi_grid(clip)?;
            assert_eq!(grid.bars, 4);
            assert_eq!(grid.notes, expected);
        }
        Ok(())
    }
}
