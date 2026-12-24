//! Exact source-frame controls for verified project captures only. Edits reuse
//! the existing full-window peak bins, including while previewing typed text.
use super::frames::{Edge, History, Span};
use super::{CloudModel, Origin, Studio, Tokens, button, interrupt};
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

fn begin(s: &mut Studio, revision: u64, edge: Edge) {
    let Some(crop) = history(s, revision) else {
        return;
    };
    let seed = crop.current.value(edge).to_string();
    let mut edit = TextEdit::new(&seed);
    edit.set_selection(0, seed.len());
    interrupt(s);
    s.grain_panel.entry = Some(Entry { edge, edit });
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

fn submit(s: &mut Studio, revision: u64) {
    let Some(next) = history(s, revision).and_then(|crop| pending(s, crop)) else {
        return;
    };
    commit(s, revision, |crop| crop.set(next));
}

fn cancel(s: &mut Studio, revision: u64) {
    if current(s, revision) {
        interrupt(s);
    }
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
    let (key, label) = match edge {
        Edge::Start => ("start", "Start"),
        Edge::End => ("end", "End excl."),
    };
    let (min, max) = crop.limits(edge);
    let mut line = row()
        .size(width, 28.)
        .gap(4.)
        .center_y()
        .child(text(label).font(LABEL).color(t.secondary).w(width - 172.));
    if let Some(entry) = s.grain_panel.entry.as_ref().filter(|e| e.edge == edge) {
        let valid = pending(s, crop).is_some();
        let entry_key = match edge {
            Edge::Start => "grain-entry-start",
            Edge::End => "grain-entry-end",
        };
        let input = text_input(&entry.edit, NUMBER)
            .key(entry_key)
            .label(format!("{label} native source frame, {min} to {max}"))
            .single_line()
            .on_mount(move |_: &mut Studio, tx| tx.focus(entry_key, false))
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
                submit(s, revision);
                tx.instant();
            })
            .on_input_key(move |s: &mut Studio, ev, tx| {
                if ev.key != Key::Escape {
                    return false;
                }
                cancel(s, revision);
                tx.instant();
                true
            });
        return line
            .child(input)
            .child(
                button(
                    t,
                    "grain-entry-accept",
                    "OK",
                    "Accept preview crop",
                    32.,
                    move |s| submit(s, revision),
                )
                .press_on_return()
                .disabled(!valid),
            )
            .child(
                button(
                    t,
                    "grain-entry-cancel",
                    "×",
                    "Cancel frame entry",
                    32.,
                    move |s| cancel(s, revision),
                )
                .press_on_return(),
            );
    }
    let value = shown(crop, m).value(edge);
    let face = button(t, &format!("grain-value-{key}"), &value.to_string(),
        &format!("{label} source frame {value}. Enter an integer from {min} to {max}"), 96., move |s| begin(s,revision,edge))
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

    #[test]
    fn exact_crop_boundary_at_final_native_frame_survives_crop_undo_print_save_and_cold_reopen()
    -> anyhow::Result<()> {
        use rizzdaw_rune::controller::manifold::grain_voice::print::recipe::Recipe;

        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("CropFinalFrame.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let src_wav = dir.path().join("Exact4800.wav");
        write_wav(&src_wav, 4800, 48_000)?;

        let track = song.ctl.add_track("Crop Final")?;
        let _src_clip = song.ctl.import_audio(&src_wav, track, 0)?;
        song.reindex();
        let ti = song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();

        let mut s = Studio::new(song);
        s.switch(crate::Page::Arrange);
        s.layout = Default::default();
        workspace::open(&mut s);
        workspace::activate_editor(&mut s, Panel::Grains);
        s.select_clip(ti, 0);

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
        assert_eq!(
            bounds,
            Span {
                start: 0,
                end: 4800
            }
        );

        let press_key = |rt: &mut Runtime<Studio>, key: Key| {
            let ev = KeyEvent::from(key);
            rt.key(ev.clone());
            rt.key_up(ev);
            rt.frame(0.016);
        };

        // 1. Negative control: 1 frame before final native frame (start = 4799, length = 1) is refused.
        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = (bounds.end - 1).to_string();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(crop_span(&rt), bounds);
        assert!(rt.find("grain-entry-start").is_some());

        // 2. Commit exact minimum 2-frame boundary right at the final native frame: [4798, 4800).
        let final_two = Span {
            start: bounds.end - 2,
            end: bounds.end,
        };
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = final_two.start.to_string();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert!(rt.find("grain-entry-start").is_none());
        assert_eq!(crop_span(&rt), final_two);
        let len_text = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("grain-crop-length"))
            .and_then(|e| e.text.clone())
            .unwrap_or_default();
        assert!(len_text.starts_with("2 fr ·"), "{len_text}");

        // 3. Negative control: End excl. 1 frame past final native frame (4801) is refused.
        rt.update(|_, tx| tx.focus("grain-value-end", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = (bounds.end + 1).to_string();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(crop_span(&rt), final_two);
        press_key(&mut rt, Key::Escape);
        assert!(rt.find("grain-entry-end").is_none());

        // 4. Local crop Undo reverts [4798, 4800) back to full bounds [0, 4800).
        assert!(rt.find("grain-undo").is_some());
        rt.click("grain-undo");
        rt.frame(0.016);
        assert_eq!(crop_span(&rt), bounds);
        assert!(rt.find("grain-undo").is_none());

        // 5. Commit a printable exact crop ending at the final native frame: [4288, 4800) (512 fr).
        let final_window = Span {
            start: bounds.end - 512,
            end: bounds.end,
        };
        rt.update(|_, tx| tx.focus("grain-value-start", true));
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        rt.update(|s, tx| {
            s.grain_panel.entry.as_mut().unwrap().edit.text = final_window.start.to_string();
            tx.instant();
        });
        rt.frame(0.016);
        press_key(&mut rt, Key::Enter);
        assert_eq!(crop_span(&rt), final_window);

        // Print a take from the exact final-frame crop, verify document undo/redo preserves the recipe crop.
        let clips_before: std::collections::HashSet<_> = rt
            .state
            .song
            .doc()
            .tracks()
            .iter()
            .flat_map(|t| t.clips().iter().map(|c| c.id()))
            .collect();
        rt.click("grain-phrase");
        rt.frame(0.016);
        for ch in "60:96".chars() {
            press_key(&mut rt, Key::Text(ch.to_string().into()));
        }
        rt.click("grain-print");
        let until = Instant::now() + Duration::from_secs(15);
        let take_clip = loop {
            rt.frame(0.016);
            if let Some(id) = rt
                .state
                .song
                .doc()
                .tracks()
                .iter()
                .flat_map(|t| t.clips().iter())
                .find(|c| !clips_before.contains(&c.id()))
                .map(|c| c.id())
                && !rt.state.song.ctl.browser_import_active()
            {
                break id;
            }
            assert!(Instant::now() < until, "{}", rt.state.notice);
            std::thread::sleep(Duration::from_millis(5));
        };
        rt.frame(0.016);

        fn find_clip(doc: &rizz_core::Document, id: rizz_core::ClipId) -> &rizz_core::Clip {
            doc.tracks()
                .iter()
                .find_map(|t| t.clip(id))
                .expect("printed take clip missing")
        }
        let recipe1 = Recipe::recall(
            rt.state.song.doc(),
            find_clip(rt.state.song.doc(), take_clip),
        )?;
        assert_eq!(recipe1.bounds, bounds.start..bounds.end);
        assert_eq!(
            recipe1.source.region(),
            final_window.start..final_window.end
        );

        // Document undo removes the printed take; redo restores it with exact [4288, 4800) crop.
        assert!(rt.state.song.ctl.undo()?);
        assert!(
            rt.state
                .song
                .doc()
                .tracks()
                .iter()
                .all(|t| t.clip(take_clip).is_none())
        );
        assert!(rt.state.song.ctl.redo()?);
        let recipe2 = Recipe::recall(
            rt.state.song.doc(),
            find_clip(rt.state.song.doc(), take_clip),
        )?;
        assert_eq!(recipe2.bounds, bounds.start..bounds.end);
        assert_eq!(
            recipe2.source.region(),
            final_window.start..final_window.end
        );

        // 6. Save, cold reopen, and recall the take via UI `grain-recall`: exact [4288, 4800) crop restored.
        let saved = dir.path().join("CropFinalFrameSaved.rizz");
        rt.state.song.ctl.save_as(&saved)?;
        drop(rt);

        let mut reopened = Studio::new(crate::Score::load(&saved, true)?);
        reopened.switch(crate::Page::Arrange);
        reopened.layout = Default::default();
        workspace::open(&mut reopened);
        workspace::activate_editor(&mut reopened, Panel::Grains);
        reopened.song.reindex();
        let take_ti = reopened
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.clip(take_clip).is_some())
            .expect("reopened take track missing");
        reopened.select_clip(take_ti, 0);
        assert_eq!(reopened.selected().unwrap().id(), take_clip);

        let mut rt2 = Runtime::new(
            reopened,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 460.),
            (760., 460.),
            Env::new(true, 1.),
        );
        rt2.poll = Some(crate::poll);
        rt2.frame(0.);
        assert!(rt2.find("grain-recall").is_some());
        rt2.click("grain-recall");
        let until = Instant::now() + Duration::from_secs(10);
        while rt2.state.grain_panel.capture.is_none() {
            assert!(Instant::now() < until, "{}", rt2.state.notice);
            rt2.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        rt2.frame(0.016);

        assert_eq!(crop_span(&rt2), final_window);
        let len_text2 = rt2
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("grain-crop-length"))
            .and_then(|e| e.text.clone())
            .unwrap_or_default();
        assert!(len_text2.starts_with("512 fr ·"), "{len_text2}");
        Ok(())
    }
}
