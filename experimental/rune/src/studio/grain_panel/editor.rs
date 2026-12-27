//! Exact source-frame controls for verified project captures only. Edits reuse
//! the existing full-window peak bins, including while previewing typed text.
use super::frames::{Edge, History, Span};
use super::{BODY, CloudModel, CloudTarget, Origin, Studio, Tokens, button, interrupt, waveform};
use crate::design::{CAPTION, NUMBER};
use rune::{El, Key, TextEdit, row, text, text_input};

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
    s.grain_panel.advanced = true;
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

pub(super) fn shown(crop: &History, m: &CloudModel) -> Span {
    crop.bounds
        .from_cloud(m.crop_start, m.crop_end)
        .unwrap_or(crop.current)
}

// The pointer can cross the opposite edge. Use it only to flag a rejected
// edit; the waveform and all times must stay on the accepted frame edges.
pub(super) fn preview_edge(s: &Studio) -> Option<(Edge, bool)> {
    let c = s.grain_panel.capture.as_ref()?;
    let Origin::Clip { crop, .. } = &c.origin else {
        return None;
    };
    if let Some(entry) = &s.grain_panel.entry {
        return Some((entry.edge, pending(s, crop).is_some()));
    }
    let m = &c.preview;
    let d = s.grain_panel.ui.drag.as_ref()?;
    if d.cloud != m.key || d.revision != m.data_revision {
        return None;
    }
    let (edge, start, end) = match d.target {
        CloudTarget::CropStart => (Edge::Start, d.current, m.crop_end),
        CloudTarget::CropEnd => (Edge::End, m.crop_start, d.current),
        _ => return None,
    };
    Some((edge, crop.bounds.from_cloud(start, end).is_some()))
}

pub(super) fn field(
    s: &Studio,
    crop: &History,
    m: &CloudModel,
    t: Tokens,
    width: f32,
    edge: Edge,
    rate: u32,
) -> El {
    let revision = m.data_revision;
    let (key, label) = match edge {
        Edge::Start => ("start", "Start"),
        Edge::End => ("end", "End"),
    };
    let (min, max) = crop.limits(edge);
    let mut line = row()
        .size(width, 28.)
        .gap(4.)
        .center_y()
        .child(text(label).font(BODY).color(t.secondary).w(width - 172.));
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
    let time = waveform::time(value - crop.bounds.start, rate);
    let display = if s.grain_panel.advanced {
        format!("{value} fr")
    } else {
        time.clone()
    };
    let face = button(t, &format!("grain-value-{key}"), &display,
        &format!("{label} source frame {value}. Enter an integer from {min} to {max}"), 96., move |s| begin(s,revision,edge))
        .a11y_value(time)
        .press_on_return()
        .help("Time from the start of the verified clip. End is exclusive. Click for exact source frames. Arrows step one frame, Shift steps 100. Home/End select the limits.")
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

pub(super) fn footer(s: &Studio, crop: &History, m: &CloudModel, t: Tokens) -> El {
    let revision = m.data_revision;
    let advanced = s.grain_panel.advanced;
    let mut footer = row().gap(4.).child(
        button(
            t,
            "grain-advanced",
            if advanced { "Time" } else { "Advanced" },
            if advanced { "Show clip time" } else { "Show absolute source frames and phrase syntax" },
            92.,
            move |s| {
                if current(s, revision) && !s.grain_panel.editing() && s.grain_panel.ui.drag.is_none() {
                    s.grain_panel.advanced = !advanced;
                }
            },
        )
        .help("Switch between time in the clip and exact source frames. Advanced also shows MIDI phrase syntax when available.")
        .press_on_return()
        .disabled(s.grain_panel.editing() || s.grain_panel.ui.drag.is_some()),
    );
    if crop.can_undo() {
        footer = footer.child(
            button(
                t,
                "grain-undo",
                "Undo",
                "Undo the last local crop",
                64.,
                move |s| commit(s, revision, History::undo),
            )
            .help("Undo the last crop edit")
            .press_on_return(),
        );
    }
    footer
}

pub(super) fn hint(s: &Studio, crop: &History, t: Tokens, width: f32) -> El {
    let (hint, color) = if let Some(entry) = &s.grain_panel.entry {
        let (min, max) = crop.limits(entry.edge);
        if pending(s, crop).is_some() {
            (format!("Preview · {min} to {max}"), t.accent)
        } else {
            (format!("Enter {min} to {max}"), t.danger)
        }
    } else if let Some((edge, valid)) = preview_edge(s) {
        if valid {
            let label = if edge == Edge::Start { "Start" } else { "End" };
            (format!("{label} · Release to set · Esc cancels"), t.accent)
        } else {
            ("Keep at least 2 frames · Esc cancels".into(), t.danger)
        }
    } else if s.grain_panel.advanced {
        ("Source frames · End is exclusive".into(), t.secondary)
    } else {
        ("Drag edges · [ trim start · ] trim end".into(), t.secondary)
    };
    text(hint.clone())
        .key("grain-crop-hint")
        .help(hint)
        .font(CAPTION)
        .color(color)
        .w(width)
        .truncate()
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
    fn waveform_crop_feedback_uses_clip_time_and_cancels_without_a_late_commit()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("CropTime.rizz"))?;
        let mut song = crate::Score::load(&path, true)?;
        let audio = dir.path().join("Source.wav");
        write_wav(&audio, 110_250, 44_100)?;
        let track = song.doc().tracks()[0].id();
        let clip = song.ctl.import_audio(&audio, track, 0)?;
        song.ctl
            .trim_clip(clip, rizz_core::edit::TrimEdge::Start, 960)?;
        song.reindex();
        let mut s = Studio::new(song);
        s.select_clip(0, 0);
        super::super::request_clip(&mut s);
        let deadline = Instant::now() + Duration::from_secs(10);
        while s.grain_panel.loader.waiting() {
            super::super::project::poll(&mut s);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let c = s.grain_panel.capture.as_ref().unwrap();
        let id = format!("wui-cloud-{}-surface", c.preview.key);
        let current = |s: &Studio| history(s, s.grain_panel.revision).unwrap().current;
        let original = Span {
            start: 22_050,
            end: 110_250,
        };
        assert_eq!(current(&s), original);
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 320.),
            (760., 320.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let read = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .and_then(|e| e.text.clone())
                .unwrap_or_default()
        };
        let [x, y, w, h] = rt.presented(&id).unwrap().0;
        let mid = y + h / 2.;
        assert!(read(&rt, "grain-crop-hint").contains("[ trim start"));
        rt.pointer_down(x + 2., mid);
        rt.pointer_move(x + w * 0.25, mid);
        rt.frame(0.016);
        assert_eq!(read(&rt, "grain-wave-time-start"), "Start  500.0 ms");
        assert_eq!(read(&rt, "grain-wave-time-end"), "End  2.000 s");
        assert_eq!(read(&rt, "grain-wave-duration"), "Duration  1.500 s");
        assert_eq!(current(&rt.state), original);
        rt.pointer_up(x + w * 0.25, mid);
        rt.frame(0.016);
        let trimmed = Span {
            start: 44_100,
            ..original
        };
        assert_eq!(current(&rt.state), trimmed);

        rt.pointer_down(x + w - 2., mid);
        rt.pointer_move(x + w * 0.125, mid);
        rt.frame(0.016);
        assert!(read(&rt, "grain-crop-hint").contains("at least 2 frames"));
        assert!(read(&rt, "grain-wave-time-end").is_empty());
        assert_eq!(read(&rt, "grain-crop-length"), "Crop  ·  1.500 s");
        rt.pointer_move(x + w * 0.75, mid);
        rt.frame(0.016);
        assert_eq!(read(&rt, "grain-wave-time-end"), "End  1.500 s");
        assert_eq!(read(&rt, "grain-wave-duration"), "Duration  1.000 s");
        assert!(read(&rt, "grain-crop-hint").contains("Esc cancels"));
        let esc = KeyEvent::from(Key::Escape);
        rt.key(esc.clone());
        rt.key_up(esc);
        rt.pointer_up(x + w * 0.75, mid);
        rt.frame(0.016);
        assert_eq!(current(&rt.state), trimmed);
        assert!(read(&rt, "grain-wave-duration").is_empty());

        rt.update(|_, tx| tx.focus(id.clone(), true));
        rt.frame(0.016);
        let key = KeyEvent::from(Key::Text("]".into()));
        rt.key(key.clone());
        rt.key_up(key);
        rt.frame(0.016);
        assert_eq!(current(&rt.state).end, 110_249);
        assert_eq!(read(&rt, "grain-crop-length"), "Crop  ·  1.499977 s");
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
}
