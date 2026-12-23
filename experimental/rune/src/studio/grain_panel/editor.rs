//! Exact source-frame controls for verified project captures only. Edits reuse
//! the existing full-window peak bins, including while previewing typed text.
use super::frames::{Edge, History, Span};
use super::{CloudModel, Origin, Studio, Tokens, button, button_tx, interrupt};
use crate::design::{CAPTION, LABEL, NUMBER};
use rune::{El, Key, TextEdit, el, row, text, text_input};

pub(super) struct Entry {
    edge: Edge,
    edit: TextEdit,
}

pub(super) fn current(s: &Studio, revision: u64) -> bool {
    s.grain_panel
        .capture
        .as_ref()
        .is_some_and(|c| c.preview.data_revision == revision && c.current(s))
}

fn history(s: &Studio, revision: u64) -> Option<&History> {
    if !current(s, revision) {
        return None;
    }
    match &s.grain_panel.capture.as_ref()?.origin {
        Origin::Clip { crop, .. } => Some(crop),
        Origin::Reference { .. } => None,
    }
}

fn begin(s: &mut Studio, revision: u64, edge: Edge) -> bool {
    let Some(crop) = history(s, revision) else {
        return false;
    };
    let seed = crop.current.value(edge).to_string();
    let mut edit = TextEdit::new(&seed);
    edit.set_selection(0, seed.len());
    interrupt(s);
    s.grain_panel.entry = Some(Entry { edge, edit });
    true
}

pub(super) fn pending(s: &Studio, crop: &History) -> Option<Span> {
    let entry = s.grain_panel.entry.as_ref()?;
    crop.parse(entry.edge, &entry.edit.text)
}

fn commit(s: &mut Studio, revision: u64, change: impl FnOnce(&mut History) -> bool) {
    if !current(s, revision) {
        return;
    }
    let Some(c) = &mut s.grain_panel.capture else {
        return;
    };
    let Origin::Clip { crop, .. } = &mut c.origin else {
        return;
    };
    if change(crop) {
        (c.preview.crop_start, c.preview.crop_end) = crop.current.normalized(crop.bounds);
    }
    // End this entry/drag and retire its callbacks even on unchanged Enter.
    interrupt(s);
}

fn submit(s: &mut Studio, revision: u64) -> bool {
    let Some(next) = history(s, revision).and_then(|crop| pending(s, crop)) else {
        return false;
    };
    commit(s, revision, |crop| crop.set(next));
    true
}

fn cancel(s: &mut Studio, revision: u64) -> bool {
    if !current(s, revision) {
        return false;
    }
    interrupt(s);
    true
}

fn nudge(s: &mut Studio, revision: u64, edge: Edge, delta: i64) {
    if s.grain_panel.entry.is_some() {
        return;
    }
    let Some(crop) = history(s, revision) else {
        return;
    };
    let (min, max) = crop.limits(edge);
    let value = crop
        .current
        .value(edge)
        .saturating_add_signed(delta)
        .clamp(min, max);
    if let Some(next) = crop.replace(edge, value)
        && next != crop.current
    {
        commit(s, revision, |crop| crop.set(next));
    }
}

fn shown(crop: &History, m: &CloudModel) -> Span {
    crop.bounds
        .from_cloud(m.crop_start, m.crop_end)
        .unwrap_or(crop.current)
}

pub(super) fn field(
    s: &Studio,
    crop: &History,
    m: &CloudModel,
    t: Tokens,
    width: f32,
    edge: Edge,
) -> El {
    let revision = m.data_revision;
    let (key, label, value_key, entry_key) = match edge {
        Edge::Start => ("start", "Start", "grain-value-start", "grain-entry-start"),
        Edge::End => ("end", "End excl.", "grain-value-end", "grain-entry-end"),
    };
    let (min, max) = crop.limits(edge);
    let mut line = row()
        .size(width, 28.)
        .gap(4.)
        .center_y()
        .child(text(label).font(LABEL).color(t.secondary).w(width - 172.));
    if let Some(entry) = s.grain_panel.entry.as_ref().filter(|e| e.edge == edge) {
        let valid = pending(s, crop).is_some();
        let input = text_input(&entry.edit, NUMBER)
            .key(entry_key)
            .label(format!("{label} native source frame, {min} to {max}"))
            .single_line()
            .size(96., 28.)
            .padding(4.)
            .fill(t.background)
            .color(t.text)
            .border(1., if valid { t.accent } else { t.danger })
            .on_edit_opt(move |s: &mut Studio| {
                if !current(s, revision) {
                    return None;
                }
                s.grain_panel
                    .entry
                    .as_mut()
                    .filter(|e| e.edge == edge)
                    .map(|e| &mut e.edit)
            })
            .on_submit(move |s: &mut Studio, tx| {
                if submit(s, revision) {
                    tx.focus(value_key, true);
                }
                tx.instant();
            })
            .on_input_key(move |s: &mut Studio, ev, tx| {
                if ev.key != Key::Escape {
                    return false;
                }
                if cancel(s, revision) {
                    tx.focus(value_key, true);
                }
                tx.instant();
                true
            });
        return line
            .child(input)
            .child(
                button_tx(
                    t,
                    "grain-entry-accept",
                    "OK",
                    "Accept preview crop",
                    32.,
                    move |s, tx| {
                        if submit(s, revision) {
                            tx.focus(value_key, true);
                        }
                    },
                )
                .press_on_return()
                .disabled(!valid),
            )
            .child(
                button_tx(
                    t,
                    "grain-entry-cancel",
                    "×",
                    "Cancel frame entry",
                    32.,
                    move |s, tx| {
                        if cancel(s, revision) {
                            tx.focus(value_key, true);
                        }
                    },
                )
                .press_on_return(),
            );
    }
    let value = shown(crop, m).value(edge);
    let face = button_tx(
        t,
        value_key,
        &value.to_string(),
        &format!("{label} source frame {value}. Enter an integer from {min} to {max}"),
        96.,
        move |s, tx| {
            if begin(s, revision, edge) {
                tx.focus(entry_key, true);
            }
        },
    )
        .press_on_return()
        .help("Type an absolute native source frame. Arrows step one frame, Shift steps 100. Home/End select the allowed limits.")
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {return false;}
            let step = if ev.mods.shift {100} else {1};
            let delta = match ev.key {
                Key::Left | Key::Down => -step,
                Key::Right | Key::Up => step,
                Key::Home => i64::MIN,
                Key::End => i64::MAX,
                _ => return false,
            };
            nudge(s,revision,edge,delta);
            tx.instant();
            true
        });
    line = line.child(face);
    for (suffix, face, delta) in [("less", "−", -1), ("more", "+", 1)] {
        line = line.child(
            button(
                t,
                &format!("grain-{key}-{suffix}"),
                face,
                &format!("{label} {suffix} by one frame"),
                32.,
                move |s| nudge(s, revision, edge, delta),
            )
            .press_on_return(),
        );
    }
    line
}

pub(super) fn footer(
    s: &Studio,
    crop: &History,
    m: &CloudModel,
    t: Tokens,
    width: f32,
    rate: u32,
) -> El {
    let revision = m.data_revision;
    let span = shown(crop, m);
    let length = span.frames();
    let mut footer = el().size(width - 76., 82.);
    if crop.can_undo() {
        footer = footer.child(
            button(
                t,
                "grain-undo",
                "Undo crop",
                "Undo the last local crop",
                100.,
                move |s| commit(s, revision, History::undo),
            )
            .absolute(0., 0.),
        );
    } else {
        footer = footer.child(
            text("Source frames")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(0., 6.),
        );
    }
    let (hint, color) = if let Some(entry) = &s.grain_panel.entry {
        let (min, max) = crop.limits(entry.edge);
        if pending(s, crop).is_some() {
            (format!("Preview · {min} to {max}"), t.accent)
        } else {
            (format!("Enter {min} to {max}"), t.danger)
        }
    } else {
        ("Click a frame to type · Min 2 frames".into(), t.secondary)
    };
    footer
        .child(
            text(format!(
                "{length} fr · {:.3} ms",
                length as f64 * 1000. / f64::from(rate)
            ))
            .key("grain-crop-length")
            .font(NUMBER)
            .color(t.text)
            .w(width)
            .absolute(0., 34.),
        )
        .child(
            text(hint)
                .key("grain-crop-hint")
                .font(CAPTION)
                .color(color)
                .w(width)
                .absolute(0., 55.),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{self, Panel};
    use rune::{Cx, Env, KeyEvent, Runtime};
    use std::{
        path::Path,
        time::{Duration, Instant},
    };

    fn write_wav(path: &Path, frames: usize, rate: u32) -> anyhow::Result<()> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec)?;
        for i in 0..frames {
            w.write_sample(((i as f32 * 0.1).sin() * 12_000.0) as i16)?;
        }
        w.finalize()?;
        Ok(())
    }

    #[test]
    fn keyboard_exact_half_open_crop_refuses_one_frame_reversed_and_out_of_range_and_handles_esc_enter()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("CropEditor.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav");
        let one_frame_wav = dir.path().join("OneFrame.wav");
        write_wav(&one_frame_wav, 1, 48_000)?;
        let short_wav = dir.path().join("ShortTenFrames.wav");
        write_wav(&short_wav, 10, 8_000)?;

        let track = song.ctl.add_track("Crop Lane")?;
        let _valid = song.ctl.import_audio(&audio, track, 0)?;
        let one_track = song.ctl.add_track("Short Lane")?;
        // 1-frame audio is refused at import time (0 ticks); a 10-frame 8kHz clip imports
        // and is refused by Granular's minimum-length check without loading.
        assert!(song.ctl.import_audio(&one_frame_wav, one_track, 0).is_err());
        let _short = song.ctl.import_audio(&short_wav, one_track, 0)?;
        song.reindex();

        let valid_ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        let one_ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == one_track)
            .unwrap();

        let mut s = Studio::new(song);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);

        // 1. 1-frame audio clip is refused cleanly without panicking or loading.
        s.select_clip(one_ti, 0);
        assert!(super::super::project::unavailable(&s, s.selected().unwrap()).is_some());
        super::super::request_clip(&mut s);
        assert!(s.grain_panel.capture.is_none());

        // 2. Load valid audio clip into Granular editor.
        s.select_clip(valid_ti, 0);
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 460.),
            (760., 460.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.frame(0.);
        rt.click("grain-selected-clip");
        let deadline = Instant::now() + Duration::from_secs(10);
        while rt.state.grain_panel.capture.is_none() {
            assert!(Instant::now() < deadline, "{}", rt.state.notice);
            rt.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.frame(0.016);

        let crop_span = |rt: &Runtime<Studio>| -> Span {
            match &rt.state.grain_panel.capture.as_ref().unwrap().origin {
                Origin::Clip { crop, .. } => crop.current,
                Origin::Reference { .. } => panic!("expected clip origin"),
            }
        };
        let bounds = match &rt.state.grain_panel.capture.as_ref().unwrap().origin {
            Origin::Clip { crop, .. } => crop.bounds,
            Origin::Reference { .. } => panic!("expected clip origin"),
        };
        assert!(bounds.frames() >= 100);

        let press_key = |rt: &mut Runtime<Studio>, key: Key| {
            let ev = KeyEvent::from(key);
            rt.key(ev.clone());
            rt.key_up(ev);
            rt.frame(0.016);
        };

        // 3. Focus Start value by keyboard and open entry with Enter.
        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.find("grain-entry-start").is_some());

        // 4. Out-of-range Start (beyond bounds.end) refused on Enter; entry stays open.
        rt.update(|s, tx| {
            let edit = &mut s.grain_panel.entry.as_mut().unwrap().edit;
            edit.text = (bounds.end + 10).to_string();
            tx.instant();
        });
        rt.frame(0.016);
        assert!(
            rt.elements()
                .iter()
                .find(|e| e.key.as_deref() == Some("grain-entry-accept"))
                .is_some_and(|e| e.disabled)
        );
        press_key(&mut rt, Key::Enter);
        assert_eq!(crop_span(&rt), bounds);
        assert!(rt.find("grain-entry-start").is_some());

        // 5. Reversed Start (bounds.end - 1 leaves < 2 frames) refused on Enter.
        rt.update(|s, tx| {
            let edit = &mut s.grain_panel.entry.as_mut().unwrap().edit;
            edit.text = (bounds.end - 1).to_string();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(crop_span(&rt), bounds);
        assert!(rt.find("grain-entry-start").is_some());

        // 6. Escape cancels cleanly without mutating the crop.
        press_key(&mut rt, Key::Escape);
        assert!(rt.find("grain-entry-start").is_none());
        assert_eq!(crop_span(&rt), bounds);

        // 7. Re-open Start by keyboard Enter, enter exact start frame, commit with Enter.
        let target_start = bounds.start + 40;
        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.find("grain-entry-start").is_some());
        rt.update(|s, tx| {
            let edit = &mut s.grain_panel.entry.as_mut().unwrap().edit;
            edit.text = target_start.to_string();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.find("grain-entry-start").is_none());
        assert_eq!(
            crop_span(&rt),
            Span {
                start: target_start,
                end: bounds.end,
            }
        );

        // 8. Focus End excl. by keyboard Enter, refuse reversed (<= target_start + 1) and out-of-range, then commit exact half-open end.
        let target_end = target_start + 25;
        rt.update(|_, tx| tx.focus("grain-value-end", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.find("grain-entry-end").is_some());

        for bad in [target_start, target_start + 1, bounds.end + 1] {
            rt.update(|s, tx| {
                let edit = &mut s.grain_panel.entry.as_mut().unwrap().edit;
                edit.text = bad.to_string();
                tx.instant();
            });
            rt.frame(0.016);
            press_key(&mut rt, Key::Enter);
            assert_eq!(crop_span(&rt).end, bounds.end);
            assert!(rt.find("grain-entry-end").is_some());
        }

        rt.update(|s, tx| {
            let edit = &mut s.grain_panel.entry.as_mut().unwrap().edit;
            edit.text = target_end.to_string();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.find("grain-entry-end").is_none());
        assert_eq!(
            crop_span(&rt),
            Span {
                start: target_start,
                end: target_end,
            }
        );
        let len_text = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("grain-crop-length"))
            .and_then(|e| e.text.clone())
            .unwrap_or_default();
        assert!(len_text.starts_with("25 fr ·"), "{len_text}");
        Ok(())
    }

    #[cfg(feature = "manifold-experimental")]
    #[test]
    fn frame_entry_keyboard_focus_after_recipe_recall_interrupted_edit_and_source_swap_prevents_stale_crop_transfer()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("CropFocus.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let source_a = dir.path().join("SourceA.wav");
        let source_b = dir.path().join("SourceB.wav");
        write_wav(&source_a, 48_000, 48_000)?;
        write_wav(&source_b, 24_000, 48_000)?;

        let track_a = song.ctl.add_track("Source A")?;
        let _clip_a = song.ctl.import_audio(&source_a, track_a, 0)?;
        let track_b = song.ctl.add_track("Source B")?;
        let _clip_b = song.ctl.import_audio(&source_b, track_b, 0)?;
        song.reindex();

        let ti_a = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track_a)
            .unwrap();
        let ti_b = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track_b)
            .unwrap();

        let mut s = Studio::new(song);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);
        s.select_clip(ti_a, 0);

        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 520.),
            (760., 520.),
            Env::new(true, 1.),
        );
        rt.poll = Some(crate::poll);
        rt.frame(0.);

        let wait_capture = |rt: &mut Runtime<Studio>| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while rt.state.grain_panel.capture.is_none() {
                assert!(Instant::now() < deadline, "{}", rt.state.notice);
                rt.frame(0.016);
                std::thread::sleep(Duration::from_millis(5));
            }
            rt.frame(0.016);
        };
        let crop_info = |rt: &Runtime<Studio>| -> (Span, Span, bool) {
            match &rt.state.grain_panel.capture.as_ref().unwrap().origin {
                Origin::Clip { crop, .. } => (crop.bounds, crop.current, crop.can_undo()),
                Origin::Reference { .. } => panic!("expected clip origin"),
            }
        };
        let press_key = |rt: &mut Runtime<Studio>, key: Key| {
            let ev = KeyEvent::from(key);
            rt.key(ev.clone());
            rt.key_up(ev);
            rt.frame(0.016);
        };

        // 1. Load Source A and set an exact crop [1200, 3600) by keyboard entry.
        rt.click("grain-selected-clip");
        wait_capture(&mut rt);
        assert_eq!(
            crop_info(&rt),
            (
                Span {
                    start: 0,
                    end: 48_000,
                },
                Span {
                    start: 0,
                    end: 48_000,
                },
                false,
            )
        );

        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-start"));
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "1200".into();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-value-start"));
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1200,
                end: 48_000,
            }
        );

        rt.update(|_, tx| tx.focus("grain-value-end", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-end"));
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "3600".into();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-value-end"));
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1200,
                end: 3600,
            }
        );

        // 2. Print a take so a recipe with crop [1200, 3600) is stored on the printed clip.
        rt.click("grain-use-phrase");
        rt.frame(0.016);
        rt.click("grain-print");
        let deadline = Instant::now() + Duration::from_secs(15);
        while super::super::print_pending(&rt.state) {
            assert!(Instant::now() < deadline, "{}", rt.state.notice);
            rt.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.frame(0.016);

        // 3. Return to chooser with the printed take selected and recall its recipe.
        rt.click("grain-sources");
        rt.frame(0.016);
        assert!(rt.find("grain-recall").is_some());
        rt.click("grain-recall");
        wait_capture(&mut rt);
        assert_eq!(
            crop_info(&rt),
            (
                Span {
                    start: 0,
                    end: 48_000,
                },
                Span {
                    start: 1200,
                    end: 3600,
                },
                false,
            )
        );
        assert!(rt.state.grain_panel.entry.is_none());

        // 4. Exact frame-entry keyboard focus after recipe recall:
        //    Enter opens & focuses entry, invalid Enter keeps focus on entry,
        //    Escape cancels & restores focus to value button, immediate Enter re-opens,
        //    valid Enter commits & restores focus to value button.
        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-start"));
        assert_eq!(
            rt.state.grain_panel.entry.as_ref().unwrap().edit.text,
            "1200"
        );

        // Invalid reversed frame leaves entry open and keeps focus on grain-entry-start.
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "3599".into();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-start"));
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1200,
                end: 3600,
            }
        );

        // Escape cancels and returns focus to grain-value-start.
        press_key(&mut rt, Key::Escape);
        assert!(rt.state.grain_panel.entry.is_none());
        assert_eq!(rt.presented_focus_key(), Some("grain-value-start"));
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1200,
                end: 3600,
            }
        );

        // Press Enter directly without refocusing to prove grain-value-start holds focus.
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-start"));
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "1500".into();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.state.grain_panel.entry.is_none());
        assert_eq!(rt.presented_focus_key(), Some("grain-value-start"));
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1500,
                end: 3600,
            }
        );

        // Accept and Cancel buttons also restore keyboard focus to grain-value-end.
        rt.update(|_, tx| tx.focus("grain-value-end", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-end"));
        assert_eq!(
            rt.state.grain_panel.entry.as_ref().unwrap().edit.text,
            "3600"
        );
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "3000".into();
            tx.instant();
        });
        rt.frame(0.016);
        rt.update(|_, tx| tx.focus("grain-entry-accept", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.state.grain_panel.entry.is_none());
        assert_eq!(rt.presented_focus_key(), Some("grain-value-end"));
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1500,
                end: 3000,
            }
        );

        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-end"));
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "2800".into();
            tx.instant();
        });
        rt.frame(0.016);
        rt.update(|_, tx| tx.focus("grain-entry-cancel", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.state.grain_panel.entry.is_none());
        assert_eq!(rt.presented_focus_key(), Some("grain-value-end"));
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1500,
                end: 3000,
            }
        );

        // 5. Interrupted edit: hide/focus-loss interrupt discards draft, rejects stale revision,
        //    and re-entering seeds from committed crop with keyboard focus.
        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-start"));
        let stale_rev = rt
            .state
            .grain_panel
            .capture
            .as_ref()
            .unwrap()
            .preview
            .data_revision;
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "1800".into();
            tx.instant();
        });
        rt.frame(0.016);
        rt.update(|s, tx| {
            super::super::interrupt(s);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(rt.state.grain_panel.entry.is_none());
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1500,
                end: 3000,
            }
        );
        assert!(!submit(&mut rt.state, stale_rev));
        assert!(!cancel(&mut rt.state, stale_rev));

        // Re-open Start: must seed from committed 1500 (not interrupted 1800) and focus input.
        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-start"));
        assert_eq!(
            rt.state.grain_panel.entry.as_ref().unwrap().edit.text,
            "1500"
        );

        // Switching to End entry mid-edit discards uncommitted Start text and focuses End entry.
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "1900".into();
            tx.instant();
        });
        rt.frame(0.016);
        rt.update(|_, tx| tx.focus("grain-value-end", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-end"));
        assert_eq!(
            rt.state.grain_panel.entry.as_ref().unwrap().edit.text,
            "3000"
        );
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1500,
                end: 3000,
            }
        );

        // 6. Source swap while frame entry is open: stale Enter cannot commit,
        //    and loading Source B gets clean bounds [0, 24000) with no stale crop or undo history.
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "2500".into();
            tx.instant();
        });
        rt.frame(0.016);
        rt.state.select_clip(ti_b, 0);
        // Before poll clears the stale capture, Enter must not commit "2500".
        let ev = KeyEvent::from(Key::Enter);
        rt.key(ev.clone());
        rt.key_up(ev);
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 1500,
                end: 3000,
            }
        );
        rt.frame(0.016);
        assert!(rt.state.grain_panel.entry.is_none());
        assert!(rt.state.grain_panel.capture.is_none());

        rt.click("grain-selected-clip");
        wait_capture(&mut rt);
        assert_eq!(
            crop_info(&rt),
            (
                Span {
                    start: 0,
                    end: 24_000,
                },
                Span {
                    start: 0,
                    end: 24_000,
                },
                false,
            )
        );
        assert!(rt.state.grain_panel.entry.is_none());

        // Keyboard frame entry works cleanly on the newly swapped Source B.
        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("grain-entry-start"));
        assert_eq!(rt.state.grain_panel.entry.as_ref().unwrap().edit.text, "0");
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = "200".into();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.state.grain_panel.entry.is_none());
        assert_eq!(rt.presented_focus_key(), Some("grain-value-start"));
        assert_eq!(
            crop_info(&rt).1,
            Span {
                start: 200,
                end: 24_000,
            }
        );
        Ok(())
    }
}
