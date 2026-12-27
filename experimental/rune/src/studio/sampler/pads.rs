//! Two views of the same cuts. Pad keys show the exported MIDI pitches;
//! pressing a tile auditions the source audio, without creating a MIDI take.
use super::{DecodedBuffer, PadDrag, Page, Palette, Source, Studio, audition, stop, wave};
use rune::{Color, El, Key, KeyEvent, Shape, Tx, canvas, el};
use std::ops::Range;

pub(super) fn switcher(s: &Studio, p: &Palette) -> El {
    let u = p.scale;
    let mut group = el().size(176. * u, 28. * u);
    for (bank, key, title, x, width, help) in [
        (
            false,
            "sampler-view-strip",
            "Slices",
            0.,
            72.,
            "Select slices and drag their boundaries",
        ),
        (
            true,
            "sampler-view-bank",
            "4 × 4 kit",
            76.,
            100.,
            "Temporary kit. Arrows move between pads, Enter previews, V focuses Velocity.",
        ),
    ] {
        let selected = bank == s.sampler.bank_open;
        group = group.child(
            p.control_tx(key, title, width, selected, move |s, tx| {
                if wave::edits::dragging(s) {
                    return;
                }
                if s.sampler.bank_open != bank {
                    stop(s);
                    s.sampler.bank_open = bank;
                }
                if bank && tx.focus_visible() {
                    tx.focus_when_shown(format!("sampler-bank-pad-{}", s.sampler.pad), true);
                }
            })
            .checked(selected)
            .help(help)
            .press_on_return()
            .absolute(x * u, 0.),
        );
    }
    group
}

/// Select silently with the keyboard, including slices too long to audition.
/// The same guarded payload remains available for a drag to an audio lane.
pub(super) fn inline(
    s: &Studio,
    p: &Palette,
    owner: &wave::Binding,
    hit: PadDrag,
    width: f32,
) -> El {
    let i = hit.pad;
    let selected = s.sampler.pad == i;
    let owner = owner.clone();
    let current = move |s: &Studio| {
        !wave::edits::dragging(s)
            && hit == PadDrag::capture(s, hit.source, i)
            && owner.current(s).is_some()
    };
    let can_play = current.clone();
    p.control_tx(
        &format!("inline-sampler-pad-{i}"),
        &format!("{:02}", i + 1),
        width,
        selected,
        move |s, tx| {
            if !tx.key_repeat() && can_play(s) {
                s.sampler.pad = i;
                audition(s, hit.source, i);
                tx.instant();
            }
        },
    )
    .checked(selected)
    .label(format!("Pad {:02}, slice {:02}, frames {} to {} exclusive", i + 1, i + 1, hit.cuts[i], hit.cuts[i + 1]))
    .drag_payload(hit)
    .help("Left/Right or Home/End selects a slice silently. Enter previews the current cut. Drag to an audio lane to print a one-shot.")
    .on_key_preview(move |s: &mut Studio, event, tx| {
        if !event.mods.is_empty() || crate::local_keyboard(s, tx)
            || s.menus.input_cutoff().is_some() || s.link.open || !current(s)
        {
            return false;
        }
        let next = match event.key {
            Key::Left => i.saturating_sub(1),
            Key::Right => (i + 1).min(15),
            Key::Home => 0,
            Key::End => 15,
            _ => return false,
        };
        stop(s);
        s.sampler.pad = next;
        tx.focus(format!("inline-sampler-pad-{next}"), true);
        tx.instant();
        true
    })
    .press_on_return()
}

// Focus follows the grid, independently of the last pad played. Leave Enter
// to the button and Space to Studio's transport capture.
fn navigate(s: &Studio, hit: PadDrag, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !event.mods.is_empty()
        || crate::local_keyboard(s, tx)
        || s.menus.input_cutoff().is_some()
        || s.link.open
        || !current(s, hit)
    {
        return false;
    }
    let i = hit.pad;
    let next = match &event.key {
        Key::Left if i % 4 > 0 => i - 1,
        Key::Right if i % 4 < 3 => i + 1,
        Key::Up if i >= 4 => i - 4,
        Key::Down if i < 12 => i + 4,
        Key::Left | Key::Right | Key::Up | Key::Down => return true,
        Key::Home => 0,
        Key::End => 15,
        Key::Text(k) if k.eq_ignore_ascii_case("v") => {
            tx.focus(format!("sampler-choice-0-{}", s.sampler.velocity), true);
            return true;
        }
        _ => return false,
    };
    tx.focus(format!("sampler-bank-pad-{next}"), true);
    true
}

// Check both the mounted button and the queued audio against the live draft.
// audition / commit_preview also resolve the selected clip and native range.
pub(super) fn current(s: &Studio, hit: PadDrag) -> bool {
    s.page == Page::Sampler
        && s.sampler.bank_open
        && s.prompt.is_none()
        && !s.lost
        && !s.record.active()
        && !s.performance_take.active()
        && !s.automation.active()
        && !crate::forge::pending(s)
        && s.selected().is_some_and(|c| c.id() == hit.source.clip)
        && hit == PadDrag::capture(s, hit.source, hit.pad)
}

// Both views read the exact half-open slice, even after a trim to one frame.
// Bound the cost of a redraw independently of clip length.
pub(super) fn thumbnail(
    audio: &DecodedBuffer,
    range: Range<usize>,
    reverse: bool,
    bins: usize,
    color: Color,
) -> Shape {
    let left = &audio.channel(0)[range.clone()];
    let right = &audio.channel(usize::from(audio.num_channels() > 1))[range];
    let mut wave = Shape::with_capacity(bins);
    for j in 0..bins {
        let bin = if reverse { bins - 1 - j } else { j };
        let lo = left.len() * bin / bins;
        let hi = (left.len() * (bin + 1) / bins).max(lo + 1);
        let peak = (lo..hi)
            .step_by((hi - lo).div_ceil(64))
            .map(|k| left[k].abs().max(right[k].abs()))
            .fold(0., f32::max)
            .clamp(0.015, 1.);
        wave = wave.rounded_rect(
            [j as f32 * 3., 50. * (1. - peak), 2., 100. * peak],
            0.5,
            color,
        );
    }
    wave.view_box(3. * bins as f32, 100.)
}

pub(super) fn bank(
    s: &Studio,
    p: &Palette,
    source: Source,
    audio: &DecodedBuffer,
    w: f32,
    h: f32,
) -> El {
    let u = p.scale;
    let a = &s.sampler;
    let gap = (h / 36.).clamp(5. * u, 8. * u);
    let width = (w - 3. * gap) / 4.;
    let height = (h - 3. * gap) / 4.;
    // Shallow docks put identity beside the waveform instead of above it.
    let shallow = height < 62. * u;
    let text_y = if shallow {
        height * 0.5 - 9. * u
    } else {
        7. * u
    };
    let (wave_x, wave_y, wave_w, wave_h) = if shallow {
        (80. * u, 5. * u, width - 146. * u, height - 10. * u)
    } else {
        (12. * u, 29. * u, width - 24. * u, height - 38. * u)
    };
    let bins = ((wave_w / (3. * u)) as usize).clamp(20, 96);
    let mut grid = el()
        .key("sampler-pad-bank")
        .role("group")
        .label("4 by 4 sample kit")
        .size(w, h);
    for i in 0..16 {
        let hit = PadDrag::capture(s, source, i);
        let active = a.pad == i;
        let key = crate::browser_forge::note_name(60 + i as u8);
        let range = source.offset + hit.cuts[i]..source.offset + hit.cuts[i + 1];
        let ms = range.len() as f64 * 1000. / f64::from(audio.sample_rate());
        let direction = if a.reverse[i] { " ←" } else { "" };
        let caption = if active {
            format!("Vel {}", a.velocity)
        } else if ms >= 1000. {
            format!("{:.2} s", ms / 1000.)
        } else {
            format!("{ms:.0} ms")
        };
        let ink = if active { p.accent } else { p.ink };
        let fill = if a.bank_preview == Some(hit) {
            p.bg.mix(p.accent, 0.12)
        } else if active {
            p.bg.mix(p.accent, 0.065)
        } else {
            p.tokens.raised
        };
        let color = if active {
            p.accent
        } else {
            p.dim.mix(p.accent, 0.35)
        };
        let shape = thumbnail(audio, range, a.reverse[i], bins, color);
        let tile = el()
            .key(format!("sampler-bank-pad-{i}"))
            .size(width, height)
            .radius(6. * u)
            .fill(fill)
            .hover_fill(fill.mix(p.accent, 0.04))
            .border(
                if active { 2. * u } else { u },
                if active { p.accent } else { p.grid },
            )
            .role("button")
            .checked(active)
            .focusable(true)
            .focus_ring(2., 1., p.ink)
            .label(format!(
                "Preview slice {:02}, {:.1} milliseconds{}, velocity {}, MIDI note {key}",
                i + 1,
                ms,
                if a.reverse[i] { ", reversed" } else { "" },
                a.velocity
            ))
            .help(format!(
                "Arrows move silently · Home/End first/last · Enter previews at velocity {} · V focuses Velocity. Cuts → MIDI writes {key} for the track instrument.",
                a.velocity,
            ))
            .on_key_preview(move |s: &mut Studio, event, tx| navigate(s, hit, event, tx))
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if !tx.key_repeat() && current(s, hit) {
                    // Even an overlong slice must remain selectable for trimming.
                    s.sampler.pad = i;
                    audition(s, source, i);
                    tx.instant();
                }
            })
            .press_on_return()
            .child(
                p.label(format!("{:02}", i + 1), 15., 780., ink)
                    .absolute(11. * u, text_y),
            )
            .child(
                p.label(format!("{key}{direction}"), 12., 650., p.tokens.tracks[1])
                    .absolute(37. * u, text_y + 2. * u),
            )
            .child(
                p.label(caption, 11., 650., if active { p.accent } else { p.dim })
                    .absolute(width - 56. * u, text_y + 2. * u),
            )
            .child(canvas(shape).size(wave_w, wave_h).absolute(wave_x, wave_y));
        grid = grid.child(tile.absolute(
            (i % 4) as f32 * (width + gap),
            (i / 4) as f32 * (height + gap),
        ));
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Controller, Score, forge::staged_afterglow, sampler::selected_region, timeline_tools,
    };
    use rune::{Env, Runtime};
    use std::sync::Arc;

    fn mounted(size: (f32, f32)) -> anyhow::Result<(rizzdaw_cli::Staging, Runtime<Studio>)> {
        let (dir, song) = staged_afterglow()?;
        let mut s = Studio::new(song);
        s.ui_zoom = 1.;
        s.select_clip(0, 0);
        timeline_tools::show(&mut s, timeline_tools::Tool::Sampler);
        // Leave the output poll detached so we can inspect the queued PCM.
        let mut rt = Runtime::new(s, crate::view, size, Env::new(true, 1.));
        rt.frame(0.);
        Ok((dir, rt))
    }

    fn click(rt: &mut Runtime<Studio>, key: &str) {
        rt.click(key);
        rt.frame(0.016);
    }

    fn open_bank(rt: &mut Runtime<Studio>) {
        rt.state.switch(Page::Sampler);
        rt.frame(0.016);
        rt.settle_all();
        click(rt, "sampler-view-bank");
    }

    fn caption(rt: &Runtime<Studio>, key: &str) -> String {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap_or_else(|| panic!("missing sampler text: {key}"))
    }

    #[test]
    fn keyboard_bank_moves_silently_and_previews_at_the_chosen_velocity() -> anyhow::Result<()> {
        use rune::{AppSpec, Mods};

        fn press(rt: &mut Runtime<Studio>, key: Key, mods: Mods) {
            let event = KeyEvent { key, mods };
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        }

        for size in [(1024., 576.), (1440., 900.)] {
            let (_dir, song) = staged_afterglow()?;
            let mut s = Studio::new(song);
            s.ui_zoom = 1.;
            s.select_clip(0, 0);
            s.switch(Page::Sampler);
            s.sampler.pad = 4;
            let (_, audio) = selected_region(&s)?;
            let before = s.song.doc().clone();
            let depth = s.song.ctl.undo_stack().undo_len();
            let steps = s.sampler.steps;
            // Exercise Studio capture and the focused control with no output poll.
            let spec = AppSpec::without_init("Studio", size, crate::view);
            let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
            rt.window_focus(true);
            rt.frame(0.);
            rt.settle_all();
            assert!(rt.state.null);
            rt.update(|_, tx| tx.focus("sampler-choice-0-64", true));
            rt.frame(0.016);
            press(&mut rt, Key::Enter, Mods::NONE);
            assert_eq!(rt.state.sampler.velocity, 64);
            rt.update(|_, tx| tx.focus("sampler-view-bank", true));
            rt.frame(0.016);
            press(&mut rt, Key::Enter, Mods::NONE);
            rt.settle_all();
            assert_eq!(rt.presented_focus_key(), Some("sampler-bank-pad-4"));
            for (key, index) in [
                (Key::Left, 4),
                (Key::Up, 0),
                (Key::End, 15),
                (Key::Right, 15),
                (Key::Down, 15),
                (Key::Home, 0),
                (Key::Down, 4),
                (Key::Right, 5),
            ] {
                press(&mut rt, key, Mods::NONE);
                let expected = format!("sampler-bank-pad-{index}");
                assert_eq!(rt.presented_focus_key(), Some(expected.as_str()));
                assert_eq!(rt.state.sampler.pad, 4);
                assert!(rt.state.sampler.pending.is_none());
            }
            let tree = rt.accessibility_tree();
            let help = tree
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some("sampler-bank-pad-5"))
                .and_then(|(_, n)| n.description())
                .expect("pad shortcut help");
            for hint in [
                "Arrows",
                "Home/End",
                "Enter",
                "velocity 64",
                "V focuses Velocity",
            ] {
                assert!(help.contains(hint), "{help}");
            }
            press(&mut rt, Key::Enter, Mods::NONE);
            assert_eq!(rt.state.sampler.pad, 5);
            let preview = rt.state.sampler.pending.clone().expect("queued slice");
            let raw = &audio.channel(0)[60_256..60_320];
            assert!(raw.iter().any(|v| v.abs() > 0.1));
            for (&sample, &input) in preview.channel(0)[256..320].iter().zip(raw) {
                assert!((sample - input * (64. / 127.)).abs() < 1e-6);
            }
            press(&mut rt, Key::Text("V".into()), Mods::SHIFT);
            assert_eq!(rt.presented_focus_key(), Some("sampler-bank-pad-5"));
            press(&mut rt, Key::Text("v".into()), Mods::NONE);
            assert_eq!(rt.presented_focus_key(), Some("sampler-choice-0-64"));
            assert!(Arc::ptr_eq(
                &preview,
                rt.state.sampler.pending.as_ref().unwrap()
            ));
            assert!(rt.state.sampler.steps == steps);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        }
        Ok(())
    }

    #[test]
    fn kit_to_midi_keeps_the_source_mix_and_destination_instrument() -> anyhow::Result<()> {
        for (size, muted) in [((1024., 576.), false), ((1440., 900.), true)] {
            let (_dir, mut s) = crate::sampler::wave::journey::fixture()?;
            let original = s.song.doc().tracks()[0].id();
            let forge = s.song.ctl.add_live_forge_track("Ballast")?;
            s.song.ctl.set_mute(original, muted)?;
            s.song.reindex();
            let before = s.song.doc().clone();
            let depth = s.song.ctl.undo_stack().undo_len();
            let mix = if muted { "muted" } else { "unmuted" };
            timeline_tools::show(&mut s, timeline_tools::Tool::Sampler);
            let mut rt = Runtime::new(s, crate::view, size, Env::new(true, 1.));
            rt.frame(0.);
            rt.settle_all();
            click(&mut rt, "inline-sampler-pad-5");
            click(&mut rt, "inline-sampler-loop");
            rt.settle_all();
            assert_eq!(
                caption(&rt, "inline-sampler-source"),
                format!("Original clip · track 01 {mix} · pad 06")
            );
            assert!(caption(&rt, "sampler-loop-preview").contains("Pad 06 · loop preview only"));
            assert!(caption(&rt, "inline-sampler-audio").contains("one-shot audio"));
            let [x, _, w, _] = rt.presented("inline-sampler-kit").unwrap().0;
            assert!(x + w <= rt.presented("inline-sampler-undo").unwrap().0[0]);
            click(&mut rt, "inline-sampler-kit");
            rt.settle_all();
            assert_eq!(rt.presented_focus_key(), Some("sampler-bank-pad-5"));
            assert!(caption(&rt, "sampler-kit-result").contains("Print adds audio at track end"));
            assert!(caption(&rt, "sampler-kit-midi").contains("copies timing to Forge"));
            // An empty sequencer can still send all the source cuts.
            click(&mut rt, "sampler-clear");
            click(&mut rt, "sampler-bank-pad-5");
            assert!(rt.state.sampler.pending.is_some());
            click(&mut rt, "sampler-midi-setup");
            rt.settle_all();
            assert!(rt.state.sampler.pending.is_none());
            assert_eq!(rt.presented_focus_key(), Some("sampler-midi-target"));
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            let info = caption(&rt, "sampler-midi-result");
            assert!(info.contains("16 editable notes → Forge") && info.contains("no kit linked"));
            click(&mut rt, "sampler-midi-groove");
            rt.settle_all();
            assert_eq!(
                rt.presented_focus_key(),
                Some("notes-grid"),
                "{}",
                rt.state.notice
            );
            assert!(rt.state.notice.ends_with(&format!("original 01 {mix}")));
            let doc = rt.state.song.doc();
            let audio = doc.track(original).unwrap();
            assert_eq!(audio.clips(), before.track(original).unwrap().clips());
            assert_eq!(audio.mute(), muted);
            let lane = doc.track(forge).unwrap();
            assert_eq!(
                lane.native_instrument(),
                before.track(forge).unwrap().native_instrument()
            );
            let take = lane.clip(rt.state.selected().unwrap().id()).unwrap();
            let grid = Controller::editable_midi_grid(lane, take)?;
            assert_eq!((grid.notes.len(), grid.notes[5].key), (16, 65));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        }
        Ok(())
    }

    #[test]
    fn missing_midi_target_opens_sounds_without_creating_a_track_or_losing_review()
    -> anyhow::Result<()> {
        for size in [(1024., 576.), (1440., 900.)] {
            let (_dir, mut s) = crate::sampler::wave::journey::fixture()?;
            let before = s.song.doc().clone();
            timeline_tools::show(&mut s, timeline_tools::Tool::Sampler);
            let mut rt = Runtime::new(s, crate::view, size, Env::new(true, 1.));
            rt.frame(0.);
            rt.settle_all();
            assert!(caption(&rt, "sampler-midi-result").contains("Sounds → Add as new track"));
            click(&mut rt, "inline-sampler-detect");
            for key in ["inline-sampler-kit", "sampler-midi-target"] {
                click(&mut rt, key);
                assert!(rt.state.notice.contains("cut preview"));
                assert!(rt.find("inline-sampler-cancel").is_some());
            }
            click(&mut rt, "inline-sampler-cancel");
            click(&mut rt, "sampler-midi-target");
            rt.settle_all();
            assert!(timeline_tools::sounds_visible(&rt.state));
            assert!(rt.find("sounds-search").is_some());
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    fn program_bar(rt: &mut Runtime<Studio>, audio: &DecodedBuffer) -> Vec<f32> {
        click(rt, "menu-view");
        rt.settle_all();
        click(rt, "sampler");
        rt.settle_all();
        click(rt, "sampler-view-bank");
        click(rt, "sampler-clear");
        // Play pad 05 softly, answer with 13, then accent 05. At 120 BPM
        // the beats are 24,000 frames apart. Leave beat four blank.
        let mut expected = vec![0.; 96_000];
        for (step, pad, velocity, start, frames) in [
            (0_usize, 4, 32, 48_128_usize, 11_872),
            (4, 12, 64, 144_000, 12_000),
            (8, 4, 96, 48_128, 11_872),
        ] {
            click(rt, &format!("sampler-choice-0-{velocity}"));
            click(rt, &format!("sampler-bank-pad-{pad}"));
            let hit = rt.state.sampler.pending.as_ref().unwrap();
            assert_eq!(hit.frames(), frames);
            // Check the source and level beyond the ramp before using the
            // entire audition (including both ramps) as the print reference.
            let raw = &audio.channel(0)[start + 256..start + 512];
            assert!(raw.iter().any(|v| v.abs() > 0.1));
            for (&played, &sample) in hit.channel(0)[256..512].iter().zip(raw) {
                assert!((played - sample * (velocity as f32 / 127.)).abs() < 1e-6);
            }
            let at = step * 6000;
            expected[at..at + frames].copy_from_slice(hit.channel(0));
            click(rt, &format!("sampler-step-{step}"));
        }
        expected
    }

    #[test]
    fn velocity_bar_and_source_cut_triggers_survive_separate_undo_and_reopen() -> anyhow::Result<()>
    {
        let (_dir, mut song) = staged_afterglow()?;
        let forge = song.ctl.add_live_forge_track("Ballast")?;
        song.reindex();
        let before = song.doc().clone();
        let depth = song.ctl.undo_stack().undo_len();
        let source = &before.tracks()[0].clips()[0];
        let clip_key = format!("clip-{}", source.id());
        let mut s = Studio::new(song);
        s.ui_zoom = 1.;
        // Keep the independent output poll detached to inspect each queued hit.
        let mut rt = Runtime::new(s, crate::view, (1600., 960.), Env::new(true, 1.));
        rt.frame(0.);
        rt.settle_all();
        assert!(rt.state.null);

        // The two breaks share media. Pick the first occurrence and listen
        // to the middle bar before widening Slice back to the whole clip.
        click(&mut rt, &clip_key);
        assert_eq!(rt.state.selected().unwrap().id(), source.id());
        let [x, y, w, h] = rt.presented("ruler").unwrap().0;
        rt.pointer_down(x + w / 8., y + h / 2.);
        rt.pointer_move(x + 3. * w / 8., y + h / 2.);
        rt.frame(0.016);
        rt.pointer_up(x + 3. * w / 8., y + h / 2.);
        rt.frame(0.016);
        click(&mut rt, "arrange-slice");
        rt.settle_all();
        click(&mut rt, "inline-sampler-pad-4");
        let (range, audio) = selected_region(&rt.state)?;
        assert_eq!((range.offset, range.frames), (48_000, 96_000));
        assert!(rt.find("inline-sampler-kit").is_none());
        assert_eq!(
            caption(&rt, "inline-sampler-persistence"),
            "Range cuts aren’t saved"
        );
        assert_eq!(rt.state.sampler.pending.as_ref().unwrap().frames(), 6000);
        click(&mut rt, "arrange-clear");
        click(&mut rt, "inline-sampler-cut-0-true");
        click(&mut rt, "inline-sampler-cut-0-true");
        click(&mut rt, "inline-sampler-undo");
        let (whole, _) = selected_region(&rt.state)?;
        assert_eq!(rt.state.sampler.boundaries(whole)[4], 48_128);

        let expected = program_bar(&mut rt, &audio);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        click(&mut rt, "sampler-print-bar");
        rt.settle_all();
        let printed = rt.state.song.doc().clone();
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            depth + 1,
            "{}",
            rt.state.notice
        );
        let bar = printed.tracks()[0]
            .clip(rt.state.selected().unwrap().id())
            .unwrap();
        assert_ne!(bar.media(), source.media());
        assert!(printed.track(forge).unwrap().clips().is_empty());
        assert_eq!(rt.state.position, 15_360);

        // At the same playhead, send the original two bars of cuts to Forge.
        click(&mut rt, &clip_key);
        click(&mut rt, "arrange-slice");
        rt.settle_all();
        click(&mut rt, "sampler-midi-groove");
        rt.settle_all();
        assert!(rt.find("notes-grid").is_some(), "{}", rt.state.notice);
        let both = rt.state.song.doc().clone();
        let take = both
            .track(forge)
            .unwrap()
            .clip(rt.state.selected().unwrap().id())
            .unwrap();
        assert_ne!(take.media(), bar.media());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);

        let check = |song: &Score| -> anyhow::Result<()> {
            let lane = song.doc().track(before.tracks()[0].id()).unwrap();
            assert_eq!(&lane.clips()[..2], before.tracks()[0].clips());
            assert_eq!(lane.clips().len(), 3);
            let clip = lane.clip(bar.id()).unwrap();
            assert_eq!((clip.start().get(), clip.end().get()), (15_360, 19_200));
            assert_eq!(clip.media(), bar.media());
            assert!(song.events(clip).is_empty() && song.peaks.contains_key(&clip.media()));
            let pcm = song.ctl.native_audio(clip.media()).unwrap();
            assert_eq!(
                (pcm.sample_rate(), pcm.num_channels(), pcm.frames()),
                (48_000, 2, 96_000)
            );
            for ch in 0..2 {
                for (i, (&sample, &want)) in pcm.channel(ch).iter().zip(&expected).enumerate() {
                    assert!(
                        (sample - want).abs() < 1e-6,
                        "channel {ch}, frame {i}: {sample} vs {want}"
                    );
                }
            }
            let owner = song.doc().track(forge).unwrap();
            let sources = song.ctl.forge_midi_sources(forge)?;
            assert_eq!(sources.len(), 1);
            let midi = owner.clip(take.id()).unwrap();
            assert!(Arc::ptr_eq(midi, &sources[0]));
            assert_eq!(midi.media(), take.media());
            assert_eq!((midi.start().get(), midi.end().get()), (15_360, 23_040));
            assert_eq!(song.events(midi).len(), 16);
            let grid = Controller::editable_midi_grid(owner, midi)?;
            assert_eq!((grid.bars, grid.notes.len()), (2, 16));
            // 25 frames per tick: pad 05 starts five ticks late after Undo cut.
            let edge = |i: i64| if i == 4 { 1925 } else { i * 480 };
            for (i, note) in grid.notes.iter().enumerate() {
                assert_eq!((note.key, note.velocity), (60 + i as u8, 127));
                let i = i as i64;
                assert_eq!(
                    (note.start, note.start + note.duration),
                    (edge(i), edge(i + 1))
                );
            }
            Ok(())
        };
        check(&rt.state.song)?;
        for (action, snapshot) in [
            ("edit-undo", &printed),
            ("edit-undo", &before),
            ("edit-redo", &printed),
            ("edit-redo", &both),
        ] {
            click(&mut rt, "menu-edit");
            rt.settle_all();
            click(&mut rt, action);
            rt.settle_all();
            assert!(
                Arc::ptr_eq(snapshot, rt.state.song.doc()),
                "{action}: {}",
                rt.state.notice
            );
        }
        let saved = rt.state.song.ctl.save_copy()?;
        drop(rt);
        let reopened = Score::load(&saved, true)?;
        assert!(!reopened.ctl.undo_stack().can_undo());
        check(&reopened)
    }

    #[test]
    fn bank_auditions_the_edited_arrange_cut_and_only_print_appends_audio() -> anyhow::Result<()> {
        for size in [(1024., 576.), (1440., 900.)] {
            let (_dir, mut rt) = mounted(size)?;
            let before = rt.state.song.doc().clone();
            let undo = rt.state.song.ctl.undo_stack().undo_len();
            let revision = rt.state.song.ctl.document_revision();
            let steps = rt.state.sampler.steps;
            let (source, audio) = selected_region(&rt.state)?;

            // Extend pad 05 in Arrange. Its end is now the start of 06 (F4).
            click(&mut rt, "inline-sampler-pad-4");
            click(&mut rt, "inline-sampler-cut-1-true");
            open_bank(&mut rt);
            assert_eq!(rt.state.sampler.pad, 4);
            click(&mut rt, "sampler-choice-0-64");
            click(&mut rt, "sampler-bank-pad-5");
            let draft = &rt.state.sampler;
            let hit = draft.bank_preview.expect("queued bank audition");
            assert!(current(&rt.state, hit) && hit.source == source);
            assert_eq!((draft.pad, hit.pad), (5, 5));
            assert_eq!(&hit.cuts[5..=6], &[60_128, 72_000]);
            assert!(rt.elements().iter().any(|e| {
                e.key.as_deref() == Some("sampler-bank-pad-5")
                    && e.label.as_deref()
                        == Some("Preview slice 06, 247.3 milliseconds, velocity 64, MIDI note F4")
            }));
            let preview = draft.pending.as_ref().unwrap();
            assert_eq!((preview.sample_rate(), preview.frames()), (48_000, 11_872));
            // Compare inside the cut, past the rack's 2 ms de-click ramp.
            let raw = &audio.channel(0)[60_256..60_320];
            assert!(raw.iter().any(|x| x.abs() > 0.1));
            for (&sample, &input) in preview.channel(0)[128..192].iter().zip(raw) {
                assert!((sample - input * (64. / 127.)).abs() < 1e-6);
            }
            assert!(draft.steps == steps);
            assert_eq!(rt.state.selected().unwrap().id(), source.clip);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.document_revision(), revision);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);

            click(&mut rt, "sampler-print-pad");
            let s = &mut rt.state;
            assert!(s.sampler.pending.is_none() && s.sampler.bank_preview.is_none());
            let clips = s.song.doc().tracks()[0].clips();
            assert_eq!(clips.len(), 3, "{}", s.notice);
            assert_eq!(&clips[..2], before.tracks()[0].clips());
            let printed = &clips[2];
            assert_eq!(s.selected().unwrap().id(), printed.id());
            assert!(s.notice.contains("Audio print") && s.notice.contains("original kept"));
            assert_eq!(printed.start().get(), 15_360);
            assert_ne!(printed.media(), source.media);
            let pcm = s.song.ctl.native_audio(printed.media()).unwrap();
            assert_eq!(pcm.frames(), 11_872);
            assert_eq!(
                &pcm.channel(0)[128..192],
                raw,
                "Print pad uses full velocity"
            );
            assert_eq!(s.song.ctl.undo_stack().undo_len(), undo + 1);
            s.undo();
            assert!(Arc::ptr_eq(&before, s.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn print_release_after_source_change_cannot_append_to_the_previous_clip() -> anyhow::Result<()>
    {
        let (_dir, mut rt) = mounted((1024., 576.))?;
        open_bank(&mut rt);
        let before = rt.state.song.doc().clone();
        for key in ["sampler-print-pad", "sampler-print-bar"] {
            rt.update(|s, _| s.select_clip(0, 0));
            rt.frame(0.016);
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.state.select_clip(0, 1);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            assert!(rt.state.notice.contains("Source or pad changed"));
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            rt.pointer_down(x, y);
            rt.update(|s, _| s.select_clip(0, 0));
            rt.frame(0.016);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            assert!(
                Arc::ptr_eq(&before, rt.state.song.doc()),
                "{key} retargeted"
            );
        }
        Ok(())
    }

    #[test]
    fn bank_rejects_a_release_over_another_clip_using_the_same_media() -> anyhow::Result<()> {
        let (_dir, mut rt) = mounted((1024., 576.))?;
        open_bank(&mut rt);
        let before = rt.state.song.doc().clone();
        let (first, _) = selected_region(&rt.state)?;
        let (x, y) = rt.find("sampler-bank-pad-5").unwrap();
        rt.pointer_down(x, y);
        rt.state.select_clip(0, 1);
        // Release against the original mounted handler, before a redraw.
        rt.pointer_up(x, y);
        rt.frame(0.016);
        let (second, _) = selected_region(&rt.state)?;
        assert_ne!(first.clip, second.clip);
        assert_eq!(first.media, second.media);
        let draft = &rt.state.sampler;
        assert_eq!(draft.pad, 0);
        assert!(draft.pending.is_none() && draft.preview.is_none() && draft.bank_preview.is_none());

        click(&mut rt, "sampler-bank-pad-5");
        let hit = rt.state.sampler.bank_preview.unwrap();
        assert!(hit.source == second && hit.pad == 5);
        assert_eq!(rt.state.sampler.pending.as_ref().unwrap().frames(), 12_000);
        click(&mut rt, "sampler-bank-stop");
        assert!(rt.state.sampler.pending.is_none() && rt.state.sampler.bank_preview.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn thumbnail_honours_trim_right_channel_and_reverse() {
        let audio =
            DecodedBuffer::new(vec![vec![1., 0., 0.25, 1.], vec![1., -0.5, 0., 1.]], 48_000)
                .unwrap();
        let color = Color::srgb(0x76e1da);
        let expected = Shape::new()
            .rounded_rect([0., 37.5, 2., 25.], 0.5, color)
            .rounded_rect([3., 25., 2., 50.], 0.5, color)
            .view_box(6., 100.);
        assert_eq!(thumbnail(&audio, 1..3, true, 2, color), expected);
        assert_ne!(thumbnail(&audio, 1..3, false, 2, color), expected);
        assert_eq!(
            thumbnail(&audio, 3..4, false, 96, color),
            thumbnail(&audio, 0..1, true, 96, color)
        );
    }
}
