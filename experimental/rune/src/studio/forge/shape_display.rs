//! Shape uses the bound editor draft, never a render plan or an applied patch.
//! The filter is a read-only small-signal reference, not envelope modulation.

use super::{ControlSection, Studio, adsr, surface};
use rizz_vm::forge::{
    Draft,
    analysis::{Response, ResponseCurve},
    envelope::{ENVELOPE_ADSR_MINIMUM_WIDTH, EnvelopeAdsrSectionView},
};
use rizzdaw_rune::design::{CAPTION, Tokens};
use rune::{El, Shape, canvas, col, row, text};
use std::cell::RefCell;

/// The 4096-sample impulse and its frequency analysis need not run again
/// when only envelope controls, patch identity or viewport size change.
#[derive(Default)]
pub(super) struct Cache(RefCell<Option<(Response, ResponseCurve)>>);

const GAP: f32 = 8.;
const FILTER_MIN: f32 = 176.;
pub(super) const BOTH_PLOTS_WIDTH: f32 = ENVELOPE_ADSR_MINIMUM_WIDTH + GAP + FILTER_MIN;

/// Fits exactly in the section's existing preview slot. Keep the envelope
/// and its keyboard lanes available at every width; drop the secondary plot
/// first. Both traces are independent of the audio device and transport.
pub(super) fn view(
    s: &Studio,
    draft: &Draft,
    section: &EnvelopeAdsrSectionView,
    t: Tokens,
    h: f32,
    enabled: bool,
) -> El {
    let preview = &section.preview;
    let w = preview.bounds.width;
    let target = draft.target();
    let envelope =
        |width| adsr::preview_strip(preview, target, section.number, t, (width, h), enabled);
    let body = row().size(w, h).key("forge-shape-display");
    if w < BOTH_PLOTS_WIDTH {
        return body.child(envelope(w));
    }
    let width = (w / 3.).floor().clamp(FILTER_MIN, 360.);
    body.gap(GAP)
        .child(envelope(w - GAP - width))
        .child(filter(s, draft, t, width, h, enabled))
}

fn filter(s: &Studio, draft: &Draft, t: Tokens, w: f32, h: f32, enabled: bool) -> El {
    // Prefer the first enabled stage. In bypass there is deliberately no
    // cutoff marker or invented roll-off, just the VM's unity response.
    let first = Response::read(draft, 1);
    let (n, response) = if first.mode() == "off" {
        let second = Response::read(draft, 2);
        if second.mode() != "off" {
            (2, second)
        } else {
            (1, first)
        }
    } else {
        (1, first)
    };
    let mut slot = s.forge.shape_response.0.borrow_mut();
    if slot.as_ref().is_some_and(|(key, _)| *key != response) {
        *slot = None;
    }
    let (settings, curve) = slot.get_or_insert_with(|| {
        let analysis = response.curve_analysis();
        (response, analysis)
    });
    let bypass = settings.mode() == "off";
    if curve.samples.len() != Response::POINTS
        || !curve.samples.iter().all(|v| v.is_finite())
        || (!bypass && curve.peak_db.is_none())
    {
        return text("Response unavailable")
            .size(w, h)
            .font(CAPTION)
            .color(t.secondary);
    }
    let (name, section) = if n == 1 {
        ("Filter A", ControlSection::Filter1)
    } else {
        ("Filter B", ControlSection::Filter2)
    };
    let target = draft.target();
    let active = enabled && surface::available(s, target);
    let title = if bypass {
        format!("{name} · bypassed")
    } else {
        let mode = match settings.mode() {
            "low" => "Low-pass",
            "high" => "High-pass",
            "band" => "Band-pass",
            mode => mode,
        };
        format!("{name} · {mode} · {:.0} Hz", settings.cutoff_hz())
    };
    let peak = curve
        .peak_db
        .map_or_else(String::new, |db| format!(" Peak {db:+.1} dB."));
    // Report the measured peak, including gain above the plot ceiling.
    let axis = match curve.peak_db {
        Some(db) if curve.positive_peak_clamped => format!("Peak {db:+.1} dB · off scale"),
        Some(db) if w >= 260. => format!("20 Hz – 20 kHz · ±36 dB · Peak {db:+.1} dB"),
        Some(db) => format!("Peak {db:+.1} dB · ±36 dB"),
        None => "20 Hz – 20 kHz · ±36 dB".into(),
    };
    let height = h - 36.;
    let x = |fraction: f32| 5. + fraction * (w - 10.);
    let y = |gain: f32| height * 0.5 - gain * (height * 0.5 - 2.);
    let mut plot = Shape::new()
        .rect([0., 0., w, height], t.background)
        .rect([5., y(0.) - 0.5, w - 10., 1.], t.text.alpha(0.28));
    for hz in [200., 2000.] {
        plot = plot.rect(
            [x(Response::frequency_x(hz)), 0., 1., height],
            t.text.alpha(0.12),
        );
    }
    if !bypass {
        plot = plot.rect(
            [x(settings.cutoff_x()), 0., 1., height],
            t.accent.alpha(0.45),
        );
    }
    let points: Vec<_> = curve
        .samples
        .iter()
        .enumerate()
        .map(|(i, &gain)| [x(i as f32 / (Response::POINTS - 1) as f32), y(gain)])
        .collect();
    let mut line = plot.stroke(points, 1.8, if bypass { t.secondary } else { t.accent });
    let color = if curve.positive_peak_clamped {
        t.warning
    } else {
        t.secondary
    };
    if let (Some(fraction), Some(db)) = (curve.peak_x, curve.peak_db) {
        let gain = (db / Response::RANGE_DB as f32).clamp(-1., 1.);
        line = line.rect([x(fraction) - 2., y(gain) - 2., 4., 4.], color);
    }
    let action = if active { "Open filter controls. " } else { "" };
    let help = format!(
        "{action}Base settings before modulation · 48 kHz small-signal analysis · logarithmic 20 Hz to 20 kHz · display limited to ±36 dB.{peak}"
    );
    let plot = col()
        .size(w, h)
        .key(format!("forge-shape-filter{n}-response"))
        .label(format!(
            "{action}{title}. Small-signal filter response.{peak}"
        ))
        .help(help)
        .child(
            text(if active {
                format!("{title}  ›")
            } else {
                title
            })
            .font(CAPTION)
            .color(if active { t.accent } else { t.text })
            .size(w, 18.)
            .truncate(),
        )
        .child(
            canvas(line.view_box(w, height))
                .size(w, height)
                .a11y_hidden(),
        )
        .child(
            text(axis)
                .key("forge-shape-filter-scale")
                .font(CAPTION)
                .color(color)
                .size(w, 18.)
                .truncate(),
        );
    if !active {
        return plot;
    }
    let session = s.session_id;
    plot.role("button")
        .focusable(!s.forge_docked())
        .focus_ring(2., 1., t.accent)
        .hover_fill(t.raised)
        .press_on_return()
        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            if session == s.session_id {
                surface::show_section(s, tx, target, section);
            }
        })
}

#[cfg(test)]
mod tests {
    use crate::{Studio, forge};
    use rizz_vm::forge::{
        Target,
        control::{Gesture, ScalarControl},
    };
    use rune::{Cx, Env, Runtime};
    use std::sync::Arc;

    #[test]
    fn shape_plot_and_design_shortcuts_keep_the_same_draft() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&folder.path().join("Shape.rizz"))?;
        let mut score = crate::Score::load(&path, true)?;
        score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let mut s = Studio::new(score);
        forge::open_first_editor_env1(&mut s);
        forge::stop_audition(&mut s);
        let draft = &mut s.forge.editor.as_mut().unwrap().draft;
        draft.set("filter1.mode", serde_json::json!("off")).unwrap();
        draft.set("filter2.mode", serde_json::json!("low")).unwrap();
        let patch = draft.patch().clone();
        let revision = draft.edit_revision();
        let source = s.song.doc().clone();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| forge::view(s, 1024., 425.),
            (1024., 425.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        for (key, visible) in [
            ("forge-shape-filter2-response", "forge-filter2-response"),
            ("forge-section-envelopes", "forge-shape-env1-trace"),
            ("instrument-design", "forge-section-osc1"),
            ("forge-section-lfo3", "forge-deep-lfo3.shape"),
            ("forge-tab-Matrix", "forge-source-lfo3"),
        ] {
            rt.settle_all();
            assert!(rt.find(key).is_some(), "{key}");
            rt.click(key);
            rt.frame(0.016);
            assert!(rt.find(visible).is_some(), "{visible}");
            if key == "instrument-design" {
                rt.settle_all();
                let rect = |key: &str| rt.presented(key).unwrap().0;
                let [_, y, _, h] = rect("forge-osc1-tuning");
                assert!(y + h <= rect("forge-keybed")[1], "tuning {y} + {h}");
                assert!(
                    rt.overflow_warnings().is_empty(),
                    "{:?}",
                    rt.overflow_warnings()
                );
            }
        }
        assert!(rt.elements().iter().any(|el| !el.exiting
            && el.key.as_deref() == Some("forge-routing-source")
            && el.text.as_deref() == Some("LFO 3 → Targets")));
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(editor.draft.edit_revision(), revision);
        assert_eq!(editor.draft.patch(), &patch);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &source));
        Ok(())
    }

    #[test]
    fn shape_follows_the_live_draft_before_apply_and_cancel_restores_it() -> anyhow::Result<()> {
        let (_dir, mut song) = forge::staged_afterglow()?;
        let track = song.ctl.add_forge_track("Gold Finch")?;
        song.reindex();
        let target = Target {
            track,
            slot: song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument()
                .unwrap()
                .id,
            revision: song.ctl.document_revision(),
        };
        let source = song.doc().clone();
        let mut s = Studio::new(song);
        forge::editor::open(&mut s, target, None);
        forge::stop_audition(&mut s);
        s.forge.controls.group = 5;
        // With the 250 ms preview hold, decay ends halfway across a one
        // second cycle. Pin a mid-level sustain clear of all other handles.
        let draft = &mut s.forge.editor.as_mut().unwrap().draft;
        for (key, plain) in [
            ("env1.attack", 0.2),
            ("env1.decay", 0.3),
            ("env1.sustain", 0.5),
            ("env1.release", 0.25),
        ] {
            ScalarControl::bind(draft, key)
                .unwrap()
                .apply(draft, Gesture::SetPlain(plain))
                .unwrap();
        }
        draft.set("filter1.mode", serde_json::json!("low")).unwrap();
        let before = draft.patch().clone();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| forge::view(s, 1000., 740.),
            (1000., 740.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        rt.settle_all();
        let [left, top, width, height] = rt.presented("forge-shape-env1-trace").unwrap().0;
        let [fx, _, fw, _] = rt.presented("forge-shape-filter1-response").unwrap().0;
        assert!(width >= 280. && height >= 96. && left + width <= fx && fx + fw <= 1000.);
        assert!(rt.elements().iter().any(|el| {
            !el.exiting
                && el.key.as_deref() == Some("forge-adsr-timing")
                && el
                    .text
                    .as_deref()
                    .is_some_and(|s| s.contains("1000 ms · 250 ms hold"))
        }));
        assert!(rt.elements().iter().any(|el| !el.exiting
            && el.key.as_deref() == Some("forge-shape-filter-scale")
            && el.text.as_deref().is_some_and(|s| s.contains("Peak "))));
        let handle = "forge-adsr-handle-decay-time-and-sustain-level";
        let (x, y) = rt.find(handle).unwrap();
        assert!((x - left - width / 2.).abs() < 1. && (y - top - height / 2.).abs() < 1.);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - (height - 18.) * 0.25);
        rt.frame(0.016);
        assert!(rt.state.forge.controls.env_drag.is_some());
        assert!(rt.find(handle).unwrap().1 < y - 10.);
        assert!(rt.elements().iter().any(|el| !el.exiting
            && el.key.as_deref() == Some("forge-adsr1-status")
            && el.text.as_deref().is_some_and(|s| s.contains("S 75%"))));
        assert!(Arc::ptr_eq(rt.state.song.doc(), &source));
        rt.cancel_pointer();
        // Rune queues the cancelled Up. Settle motion and dispatch that
        // event before checking both the transaction and the restored handle.
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.state.forge.controls.env_drag.is_none());
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.patch(),
            &before
        );
        assert!((rt.find(handle).unwrap().1 - y).abs() < 1.);
        // A release can be the only event at the final position. This
        // finishes the gesture, but applying the patch stays host-owned.
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 12.);
        rt.frame(0.016);
        rt.pointer_up(x, y + (height - 18.) * 0.25);
        rt.frame(0.016);
        assert!(rt.state.forge.controls.env_drag.is_none());
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert!((draft.plain("env1.sustain").unwrap() - 0.25).abs() < 0.001);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &source));
        Ok(())
    }
}
