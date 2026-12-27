//! Shape uses the bound editor draft, never a render plan or an applied patch.
//! The filter is a read-only small-signal reference, not envelope modulation.

use super::{Studio, adsr};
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

/// Fits exactly in the section's existing preview slot. Keep the envelope
/// and its keyboard lanes available at every width; drop the secondary plot
/// first. Both traces are independent of the audio device and transport.
pub(super) fn view(
    s: &Studio,
    draft: &Draft,
    section: &EnvelopeAdsrSectionView,
    t: Tokens,
    enabled: bool,
) -> El {
    let preview = &section.preview;
    let (w, h) = (preview.bounds.width, preview.bounds.height);
    let envelope =
        |width| adsr::preview_strip(preview, draft.target(), section.number, t, width, enabled);
    let body = row().size(w, h).key("forge-shape-display");
    if w < ENVELOPE_ADSR_MINIMUM_WIDTH + GAP + FILTER_MIN {
        return body.child(envelope(w));
    }
    let width = (w / 3.).floor().clamp(FILTER_MIN, 360.);
    body.gap(GAP).child(envelope(w - GAP - width)).child(filter(
        &s.forge.shape_response,
        draft,
        t,
        width,
        h,
    ))
}

fn filter(cache: &Cache, draft: &Draft, t: Tokens, w: f32, h: f32) -> El {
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
    let mut slot = cache.0.borrow_mut();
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
    let title = if bypass {
        "Filters bypassed · 0 dB".to_owned()
    } else {
        format!(
            "F{n} · {} · {:.0} Hz",
            settings.mode(),
            settings.cutoff_hz()
        )
    };
    let peak = curve
        .peak_db
        .map_or_else(String::new, |db| format!(" Peak {db:+.1} dB."));
    let axis = if let Some(db) = curve.peak_db.filter(|_| curve.positive_peak_clamped) {
        format!("Peak {db:+.1} dB · off scale")
    } else {
        "20 Hz – 20 kHz · ±36 dB".into()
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
    let line = plot.stroke(points, 1.8, if bypass { t.secondary } else { t.accent });
    let color = if curve.positive_peak_clamped {
        t.warning
    } else {
        t.secondary
    };
    let help = format!(
        "48 kHz small-signal analysis · logarithmic 20 Hz to 20 kHz · display limited to ±36 dB.{peak}"
    );
    col()
        .size(w, h)
        .key(format!("forge-shape-filter{n}-response"))
        .label(format!("{title}. Small-signal filter response.{peak}"))
        .help(help)
        .child(
            text(title)
                .font(CAPTION)
                .color(t.text)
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
                .font(CAPTION)
                .color(color)
                .size(w, 18.)
                .truncate(),
        )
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
        rt.settle_all();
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
