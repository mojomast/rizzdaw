//! Read-only A/B steps inside the loaded-patch comparison. Only the existing
//! audition worker consumes the selected patch. Apply always owns the draft.
use super::{Dock, Editor, Studio, Tokens, comparison, fx};
use rizz_vm::forge::Draft;
use rizzdaw_rune::design::CAPTION;
use rune::{El, Phase, Shape, canvas, col, row, text};
use serde_json::json;

const LAST: u8 = 8;
const PAD: f32 = 144.;
const KEYS: [&str; 3] = ["osc1.pos", "osc1.level", "filter1.cutoff"];
const UNSUPPORTED: &str = "To morph, edit only Osc 1 position, Osc 1 level or Filter 1 cutoff.";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Position {
    osc: u8,
    cutoff: u8,
}

impl Position {
    const fn linked(step: u8) -> Self {
        Self {
            osc: step,
            cutoff: step,
        }
    }

    fn from_pad(x: f32, y: f32) -> Option<Self> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let step = |v: f32| {
            ((v - 9.) / (PAD - 18.) * f32::from(LAST))
                .round()
                .clamp(0., f32::from(LAST)) as u8
        };
        Some(Self {
            osc: step(x),
            cutoff: step(PAD - y),
        })
    }
}

// Both endpoints belong to the same bound VM draft. Compare even inactive
// settings and omitted overrides; replacement mappings and Grit live outside
// patch JSON and cannot be represented by an intermediate audition patch.
fn compatible(draft: &Draft) -> bool {
    let (a, b) = (draft.original(), draft.patch());
    let (Some(left), Some(right)) = (a["set"].as_object(), b["set"].as_object()) else {
        return false;
    };
    let (Some(am), Some(bm)) = (a.as_object(), b.as_object()) else {
        return false;
    };
    am.keys()
        .chain(bm.keys())
        .all(|k| k == "set" || am.get(k) == bm.get(k))
        && left
            .keys()
            .chain(right.keys())
            .all(|k| KEYS.contains(&k.as_str()) || left.get(k) == right.get(k))
        && draft
            .request()
            .is_some_and(|r| !r.replace && r.grit.is_none())
}

fn two_axes(draft: &Draft) -> bool {
    let changed = |key: &str| draft.original()["set"].get(key) != draft.patch()["set"].get(key);
    changed(KEYS[2]) && (changed(KEYS[0]) || changed(KEYS[1]))
}

fn point(draft: &Draft, at: Position) -> Result<String, String> {
    if at.osc > LAST
        || at.cutoff > LAST
        || !compatible(draft)
        || (at.osc != at.cutoff && !two_axes(draft))
    {
        return Err(UNSUPPORTED.into());
    }
    let serialize = |d: &Draft| -> Result<String, String> {
        String::from_utf8(d.preview().to_bounded_json()?).map_err(|e| e.to_string())
    };
    if at == Position::linked(LAST) {
        return serialize(draft);
    }
    let a = Draft::new(draft.target(), draft.original().clone())?;
    if at == Position::linked(0) {
        return serialize(&a);
    }
    // Resolve implicit values through the VM. Cutoff travels logarithmically
    // in Hz. At each axis endpoint preserve even the absence of an override.
    let mut patch = a.patch().clone();
    let set = patch["set"].as_object_mut().ok_or(UNSUPPORTED)?;
    for key in KEYS {
        let step = if key == KEYS[2] { at.cutoff } else { at.osc };
        if step == 0 {
            continue;
        }
        if step == LAST {
            if let Some(value) = draft.patch()["set"].get(key) {
                set.insert(key.into(), value.clone());
            } else {
                set.remove(key);
            }
            continue;
        }
        let t = f64::from(step) / f64::from(LAST);
        let wire = |d: &Draft| d.value(key).and_then(|v| v.as_f64()).ok_or(key);
        let (x, y) = (wire(&a)?, wire(draft)?);
        if x != y {
            set.insert(
                key.into(),
                json!((x + t * (y - x)).clamp(x.min(y), x.max(y))),
            );
        }
    }
    serialize(&Draft::new(draft.target(), patch)?)
}

struct Selection {
    scope: String,
    at: Position,
    patch: String,
}

#[derive(Default)]
pub(in crate::forge) struct State {
    selected: Option<Selection>,
    observed: (u64, u64, Position),
    revision: u64,
}

impl State {
    fn position(&self, scope: &str) -> Position {
        self.selected
            .as_ref()
            .filter(|p| p.scope == scope)
            .map_or(Position::default(), |p| p.at)
    }

    /// Called only when a settled worker request actually needs its payload.
    pub(in crate::forge) fn preview(&self) -> Option<String> {
        self.selected.as_ref().map(|p| p.patch.clone())
    }
}

/// Use in both poll_audition and output_changed *before* draining results.
/// A tuple avoids collisions between edit, compare and preview counters. An
/// untouched editor remains at revision zero and never requests playback.
pub(in crate::forge) fn audition_revision(e: &mut Editor) -> u64 {
    let inspecting = e.compare.sync(&e.draft).is_ok() && e.compare.comparing() && !e.submitted;
    if e.explore
        .selected
        .as_ref()
        .is_some_and(|p| !inspecting || p.scope != comparison::key(e))
    {
        e.explore.selected = None;
        // Print submission handles retirement itself and remembers whether
        // the draft may resume. Restore and edits settle on a new revision.
        if !e.submitted {
            e.audition.cancel_preview();
        }
    }
    let state = &mut e.explore;
    let at = state
        .selected
        .as_ref()
        .map_or(Position::default(), |p| p.at);
    let stamp = (e.draft.edit_revision(), e.compare.compare_revision(), at);
    if state.observed != stamp {
        state.observed = stamp;
        state.revision = state.revision.wrapping_add(1);
    }
    state.revision
}

fn choose(s: &mut Studio, scope: &str, at: Position) {
    let Some(e) = s.forge.editor.as_ref() else {
        return;
    };
    if !e.writable(s, e.draft.target())
        || s.forge.picker.is_some()
        || !e.compare.comparing()
        || comparison::key(e) != scope
    {
        return;
    }
    let Some(e) = s.forge.editor.as_mut() else {
        return;
    };
    if e.compare.sync(&e.draft).is_err()
        || !e.compare.comparing()
        || e.explore.position(scope) == at
    {
        return;
    }
    match point(&e.draft, at) {
        Ok(patch) => {
            e.audition.replace_preview();
            // At A the usual loaded-patch inspection already supplies the bytes.
            e.explore.selected = (at != Position::linked(0)).then(|| Selection {
                scope: scope.to_owned(),
                at,
                patch,
            });
        }
        Err(error) => s.notice = error,
    }
}

#[derive(Clone, Copy)]
enum Axis {
    Osc,
    Cutoff,
}

impl Axis {
    fn action(self, scope: String, delta: i8) -> impl Fn(&mut Studio, &mut rune::Tx) {
        // Several activations can share a rendered frame. Only capture the
        // direction; both coordinates belong to the latest accepted point.
        move |s, _| {
            let Some(e) = &s.forge.editor else { return };
            let mut at = e.explore.position(&scope);
            let value = match self {
                Self::Osc => &mut at.osc,
                Self::Cutoff => &mut at.cutoff,
            };
            *value = value.saturating_add_signed(delta).min(LAST);
            choose(s, &scope, at);
        }
    }
}

pub(super) fn status(e: &Editor) -> Option<String> {
    let p = e.explore.selected.as_ref()?;
    (e.compare.comparing() && p.scope == comparison::key(e)).then(|| {
        if p.at.osc == p.at.cutoff {
            format!(
                "A/B · {}% draft",
                f32::from(p.at.osc) * 100. / f32::from(LAST)
            )
        } else {
            format!("XY · X {}/8 · Y {}/8", p.at.osc, p.at.cutoff)
        }
    })
}

pub(super) fn height(draft: &Draft) -> f32 {
    33. + if two_axes(draft) && compatible(draft) {
        PAD + 6.
    } else {
        0.
    }
}

/// The linked row occupies 466 pt inside the minimum 488 pt inset.
pub(super) fn view(e: &Editor, t: Tokens, dock: &Dock) -> El {
    if !compatible(&e.draft) {
        return text(UNSUPPORTED)
            .key("forge-explore-refusal")
            .font(CAPTION)
            .color(t.secondary)
            .h(30.)
            .truncate()
            .help(UNSUPPORTED);
    }
    let scope = comparison::key(e);
    let selected = e.explore.position(&scope);
    let mut strip = row()
        .gap(4.)
        .center_y()
        .role("group")
        .label("Explore A loaded to B draft. Preview only.")
        .child(
            text("A Loaded → B Draft")
                .w(142.)
                .font(CAPTION)
                .color(t.secondary),
        );
    for step in 0..=LAST {
        let key = format!("forge-explore-{step}");
        let name = match step {
            0 => "A".into(),
            LAST => "B".into(),
            _ => step.to_string(),
        };
        let percent = f32::from(step) * 100. / f32::from(LAST);
        let label = format!("Preview {percent}% toward draft");
        let at = Position::linked(step);
        let face = fx::button(t, key.clone(), &name, 32., selected == at, true, |_| {})
            .role("radio")
            .checked(selected == at)
            .label(label.clone())
            .help(format!(
                "{label}. Enable Audition to listen. Back to draft keeps your edits."
            ));
        let binding = scope.clone();
        strip = strip.child(dock.button(face, key, move |s, _| choose(s, &binding, at)));
    }
    let mut body = col()
        .key(format!("forge-explore-{scope}"))
        .gap(6.)
        .child(strip);
    if two_axes(&e.draft) {
        body = body.child(pad(scope, selected, t, dock));
    }
    body
}

/// Pointer release selects one point. Moving and cancelling never submit
/// a render; the two pairs of buttons expose the same grid to the dock.
fn pad(scope: String, at: Position, t: Tokens, dock: &Dock) -> El {
    let coord = |step| 9. + f32::from(step) * (PAD - 18.) / f32::from(LAST);
    let mut plot = Shape::new().rect([0., 0., PAD, PAD], t.background);
    for i in 0..=LAST {
        let p = coord(i);
        plot = plot
            .rect([p, 9., 1., PAD - 18.], t.text.alpha(0.16))
            .rect([9., p, PAD - 18., 1.], t.text.alpha(0.16));
    }
    let x = coord(at.osc);
    let y = PAD - coord(at.cutoff);
    let plot = plot
        .stroke(
            vec![[9., PAD - 9.], [PAD - 9., 9.]],
            1.5,
            t.accent.alpha(0.5),
        )
        .rect([x - 5., y - 5., 10., 10.], t.accent);
    let binding = scope.clone();
    let surface = canvas(plot.view_box(PAD, PAD))
        .key("forge-explore-xy")
        .size(PAD, PAD)
        .label("XY preview. Right moves Osc 1 toward B. Up moves cutoff toward B.")
        .on_drag(move |s: &mut Studio, d, tx| {
            if d.phase == Phase::Up
                && !d.cancelled()
                && let Some(next) = Position::from_pad(d.x, d.y)
            {
                choose(s, &binding, next);
                tx.instant();
            }
        });
    let mut controls = col().gap(6.).child(
        text("Release to preview · A at bottom left")
            .font(CAPTION)
            .color(t.secondary),
    );
    for (axis, id, name, step) in [
        (Axis::Osc, "x", "X · Osc 1", at.osc),
        (Axis::Cutoff, "y", "Y · Cutoff", at.cutoff),
    ] {
        let mut lane = row().center_y().gap(6.).child(
            text(format!("{name}  {step}/8"))
                .w(140.)
                .font(CAPTION)
                .color(t.text),
        );
        for (glyph, action, end, delta, enabled) in [
            ("−", "Decrease", "A", -1, step > 0),
            ("+", "Increase", "B", 1, step < LAST),
        ] {
            let key = format!("forge-explore-{id}-{action}");
            let face = fx::button(t, key.clone(), glyph, 36., false, enabled, |_| {})
                .label(format!("{action} {name} toward {end}"));
            lane = lane.child(if enabled {
                dock.button(face, key, axis.action(scope.clone(), delta))
            } else {
                face
            });
        }
        controls = controls.child(lane);
    }
    row().gap(12.).center_y().child(surface).child(controls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge;
    use rizz_core::{DeviceId, TrackId};
    use rizz_vm::forge::{Preset, Target};
    use serde_json::Value;
    use std::sync::Arc;

    #[test]
    fn wire_steps_preserve_implicit_defaults_routes_and_apply_identity() {
        let target = Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 42,
        };
        let mut draft = Draft::new(
            target,
            json!({
                "version": 1,
                "set": {"osc1.table":"Basic", "filter1.mode":"low", "filter1.cutoff":0.25},
                "route": [{"slot":1, "source":"velocity", "dest":"filter1.cutoff", "depth":0.0625}]
            }),
        )
        .unwrap();
        draft.set("osc1.pos", json!(1.0)).unwrap();
        draft.set("filter1.cutoff", json!(0.75)).unwrap();
        let request = draft.request();
        let revision = draft.edit_revision();
        for step in 0..=8 {
            let patch: Value =
                serde_json::from_str(&point(&draft, Position::linked(step)).unwrap()).unwrap();
            assert_eq!(patch["route"], draft.original()["route"]);
            assert!(patch["set"].get("osc1.level").is_none());
            if step == 0 {
                assert_eq!(&patch, draft.original());
            } else if step == 8 {
                assert_eq!(&patch, draft.patch());
            }
            let preview = Draft::new(target, patch).unwrap();
            let t = f64::from(step) / 8.;
            assert_eq!(preview.plain("osc1.pos"), Some(t));
            let hz = preview.plain("filter1.cutoff").unwrap();
            assert!((hz - 20. * 1000_f64.powf(0.25 + t * 0.5)).abs() < 1e-8);
        }
        assert_eq!(draft.request(), request);
        assert_eq!(draft.edit_revision(), revision);
        assert!(point(&draft, Position::linked(9)).is_err());
        assert!(point(&draft, Position::linked(u8::MAX)).is_err());
        assert!(Position::from_pad(f32::NAN, 0.).is_none());
        assert!(Position::from_pad(0., f32::INFINITY).is_none());
        for osc in 0..=8 {
            for cutoff in 0..=8 {
                let at = Position { osc, cutoff };
                let body = point(&draft, at).unwrap();
                let preview = Draft::new(target, serde_json::from_str(&body).unwrap()).unwrap();
                assert_eq!(preview.plain("osc1.pos"), Some(f64::from(osc) / 8.));
                assert_eq!(
                    preview.value("filter1.cutoff"),
                    Some(json!(0.25 + f64::from(cutoff) / 16.))
                );
                assert_eq!(preview.patch()["route"], draft.original()["route"]);
            }
        }
        for (key, value) in [
            ("osc1.table", json!("Quiet Nave")),
            ("filter1.mode", json!("high")),
            ("routing", json!("parallel")),
            ("matrix.1.depth", json!(0.75)),
        ] {
            let mut incompatible = Draft::new(target, draft.patch().clone()).unwrap();
            incompatible.set(key, value).unwrap();
            for step in [0, 4, 8] {
                assert!(
                    point(&incompatible, Position::linked(step)).is_err(),
                    "{key} at {step}"
                );
            }
        }
        let mut rerouted = Draft::new(target, draft.patch().clone()).unwrap();
        rerouted.route(1, None).unwrap();
        assert!(point(&rerouted, Position::linked(4)).is_err());
        // Even an identical-looking preset can replace external macro mappings.
        draft
            .select(&Preset {
                name: "Replacement".into(),
                patch: draft.patch().clone(),
                mappings: vec![],
            })
            .unwrap();
        assert!(point(&draft, Position::linked(4)).is_err());
    }

    #[test]
    fn nine_steps_render_the_bound_score_and_measure_adjacent_pcm() -> anyhow::Result<()> {
        use rizzdaw_rune::controller::{Controller, MidiNote};
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut ctl = Controller::open(Controller::create(&dir.path().join("Song.rizz"))?, true)?;
        let track = ctl.add_forge_track("Gold Finch")?;
        ctl.record_midi(
            track,
            0,
            vec![MidiNote {
                start: 0,
                duration: 960,
                key: 64,
                velocity: 90,
            }],
        )?;
        let doc = ctl.project().clone();
        let slot = doc.track(track).unwrap().native_instrument().unwrap();
        let target = Target {
            track,
            slot: slot.id,
            revision: ctl.document_revision(),
        };
        let mut draft = Draft::new(target, serde_json::from_str(&slot.patch_json)?).unwrap();
        draft.set("osc1.pos", json!(0.80)).unwrap();
        draft.set("osc1.level", json!(0.36)).unwrap();
        draft.set("filter1.cutoff", json!(0.83)).unwrap();
        let request = draft.request();
        let render = |body: &str| -> anyhow::Result<Vec<f32>> {
            let audio = forge::audition::offline_render(&doc, track, slot.id, body)
                .map_err(anyhow::Error::msg)?;
            Ok([audio.channel(0), audio.channel(1)].concat())
        };
        let a = render(&slot.patch_json)?;
        let b = render(&draft.patch().to_string())?;
        let rms = |samples: &[f32]| {
            (samples.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / samples.len() as f64)
                .sqrt()
        };
        let mut last = a.clone();
        for step in 0..=8 {
            let pcm = render(&point(&draft, Position::linked(step)).unwrap())?;
            assert_eq!(pcm.len(), a.len());
            assert!(pcm.iter().all(|v| v.is_finite()));
            let level = rms(&pcm);
            let peak = pcm.iter().fold(0_f32, |m, x| m.max(x.abs()));
            assert!(level > 1e-5);
            let change_db = 20. * (level / rms(&last)).log10();
            let delta = rms(&pcm
                .iter()
                .zip(&last)
                .map(|(x, y)| x - y)
                .collect::<Vec<_>>());
            println!(
                "A/B {step}/8 rms={level:.6} peak={peak:.6} change_db={change_db:+.3} adjacent_rms={delta:.6}"
            );
            // Fixture bounds on separate, settled notes; no claim about a live ramp.
            if step > 0 {
                assert!(change_db.abs() < 3.0 && delta > 1e-6 && delta < level * 0.5);
            }
            if step == 0 || step == 8 {
                let reference = if step == 0 { &a } else { &b };
                assert_eq!(pcm.len(), reference.len());
                assert!(
                    pcm.iter()
                        .zip(reference)
                        .all(|(x, y)| x.to_bits() == y.to_bits())
                );
            } else if step == 4 {
                let residual: Vec<_> = pcm
                    .iter()
                    .zip(a.iter().zip(&b))
                    .map(|(x, (a, b))| x - (a + b) * 0.5)
                    .collect();
                assert!(rms(&residual) > 1e-6);
            }
            last = pcm;
        }
        assert_eq!(draft.request(), request);
        assert!(Arc::ptr_eq(&doc, ctl.project()));
        assert_eq!(ctl.document_revision(), target.revision);
        Ok(())
    }

    fn session() -> anyhow::Result<(rizzdaw_cli::Staging, Studio, Target)> {
        let (dir, mut song) = forge::staged_afterglow()?;
        let track = song.ctl.add_forge_track("Gold Finch")?;
        song.reindex();
        let doc = song.doc().clone();
        let target = Target {
            track,
            slot: doc.track(track).unwrap().native_instrument().unwrap().id,
            revision: song.ctl.document_revision(),
        };
        let mut s = Studio::new(song);
        forge::editor::open(&mut s, target, None);
        forge::stop_audition(&mut s);
        let e = s.forge.editor.as_mut().unwrap();
        assert_eq!(audition_revision(e), 0);
        e.draft.set("filter1.cutoff", json!(0.83)).unwrap();
        Ok((dir, s, target))
    }

    fn controlled_compare(s: &mut Studio) -> String {
        let e = s.forge.editor.as_mut().unwrap();
        e.draft.set("osc1.pos", json!(0.25)).unwrap();
        assert!(e.compare.begin(&e.draft).unwrap());
        e.audition.use_manual_worker();
        e.audition.set_enabled(true);
        comparison::key(e)
    }

    fn poll_preview(s: &mut Studio, elapsed_ms: u64) -> &mut Editor {
        // Only simulate the healthy snapshot. The controller stays on null
        // audio and the manual worker stops at the output request.
        let mut info = s.song.ctl.telemetry();
        info.null_audio = false;
        s.null = false;
        s.null_explicit = false;
        let e = s.forge.editor.as_mut().unwrap();
        e.audition.set_elapsed_ms(elapsed_ms);
        forge::poll_audition(s, &mut rune::Tx::default(), Some(&info));
        s.forge.editor.as_mut().unwrap()
    }

    #[test]
    fn changed_xy_retires_loop_and_rejects_late_completion() -> anyhow::Result<()> {
        let (_dir, mut s, _) = session()?;
        let scope = controlled_compare(&mut s);
        let first = Position { osc: 2, cutoff: 6 };
        choose(&mut s, &scope, first);
        let e = poll_preview(&mut s, 350);
        let (installed, patch) = e.audition.take_job();
        assert_eq!(patch, point(&e.draft, first).unwrap());
        e.audition.complete_job(installed, Ok(()));
        assert!(poll_preview(&mut s, 0).audition.output_requested());
        choose(&mut s, &scope, first);
        assert!(s.forge.editor.as_ref().unwrap().audition.output_requested());

        let next = Position { osc: 2, cutoff: 7 };
        choose(&mut s, &scope, next);
        let e = s.forge.editor.as_ref().unwrap();
        assert!(!e.audition.output_requested(), "stop before polling");
        assert_eq!(poll_preview(&mut s, 349).audition.in_flight, 0);
        let e = poll_preview(&mut s, 350);
        let (late, patch) = e.audition.take_job();
        assert_eq!(patch, point(&e.draft, next).unwrap());
        let revision = audition_revision(e);

        // Back to the very same observed revision before the next poll.
        choose(&mut s, &scope, first);
        choose(&mut s, &scope, next);
        let e = s.forge.editor.as_mut().unwrap();
        assert_eq!(audition_revision(e), revision);
        e.audition.complete_job(late, Ok(()));
        let e = poll_preview(&mut s, 349);
        assert_eq!(e.audition.in_flight, 0);
        assert!(!e.audition.output_requested());
        let e = poll_preview(&mut s, 350);
        let (fresh, replacement) = e.audition.take_job();
        assert_ne!(fresh, late);
        assert_eq!(replacement, patch);
        e.audition.complete_job(fresh, Err("render rejected"));
        let e = poll_preview(&mut s, 0);
        assert_eq!(e.audition.status(), Some("render rejected"));
        assert!(!e.audition.output_requested());
        Ok(())
    }

    #[test]
    fn failed_compare_print_requeues_only_the_editable_draft() -> anyhow::Result<()> {
        let (_dir, mut s, _) = session()?;
        let scope = controlled_compare(&mut s);
        choose(&mut s, &scope, Position::linked(3));
        let e = poll_preview(&mut s, 350);
        let (late, inspected) = e.audition.take_job();
        let draft = String::from_utf8(e.draft.preview().to_bounded_json().unwrap())?;
        assert_ne!(inspected, draft);
        let request = e.draft.request();
        forge::editor::print_submitted(e);
        assert!(e.submitted && !e.compare.comparing() && e.explore.preview().is_none());
        assert!(!e.audition.output_requested());
        assert_eq!(poll_preview(&mut s, 350).audition.in_flight, 1);

        forge::editor::finished(&mut s, None);
        let e = s.forge.editor.as_ref().unwrap();
        assert!(!e.submitted && e.audition.enabled());
        assert_eq!(e.draft.request(), request);
        let e = poll_preview(&mut s, 350);
        assert_eq!(e.audition.in_flight, 2);
        let (retry, patch) = e.audition.take_job();
        assert_ne!(retry, late);
        assert_eq!(patch, draft);
        // The queued revision now matches B; generation must reject A/B.
        e.audition.complete_job(late, Ok(()));
        let e = poll_preview(&mut s, 0);
        assert_eq!(e.audition.in_flight, 1);
        assert!(!e.audition.output_requested());
        e.audition.complete_job(retry, Ok(()));
        let e = poll_preview(&mut s, 350);
        assert!(e.audition.output_requested());
        assert_eq!(e.audition.in_flight, 0);
        Ok(())
    }

    #[test]
    fn failed_compare_print_respects_revocation_and_stale_owner() -> anyhow::Result<()> {
        for case in ["disabled", "driver", "missing telemetry", "stale"] {
            let (_dir, mut s, target) = session()?;
            let scope = controlled_compare(&mut s);
            choose(&mut s, &scope, Position::linked(4));
            let e = poll_preview(&mut s, 350);
            let (id, _) = e.audition.take_job();
            e.audition.complete_job(id, Ok(()));
            let e = poll_preview(&mut s, 0);
            assert!(e.audition.output_requested());
            forge::editor::print_submitted(e);
            assert!(!e.audition.output_requested());
            match case {
                "disabled" => forge::stop_audition(&mut s),
                "driver" => forge::output_changed(&mut s),
                "missing telemetry" => forge::poll_audition(&mut s, &mut rune::Tx::default(), None),
                _ => s
                    .song
                    .ctl
                    .rename_track(target.track, "Changed during print")?,
            }
            forge::editor::finished(&mut s, None);
            let e = poll_preview(&mut s, 350);
            assert!(!e.audition.output_requested(), "{case}");
            assert_eq!(e.audition.in_flight, 0, "{case}");
        }
        Ok(())
    }

    #[test]
    fn queued_axis_actions_use_latest_point_and_original_scope() -> anyhow::Result<()> {
        let (_dir, mut s, _) = session()?;
        let scope = controlled_compare(&mut s);
        let mut tx = rune::Tx::default();
        choose(&mut s, &scope, Position::linked(4));
        let right = Axis::Osc.action(scope.clone(), 1);
        let down = Axis::Cutoff.action(scope.clone(), -1);
        right(&mut s, &mut tx);
        down(&mut s, &mut tx);
        right(&mut s, &mut tx);
        let e = poll_preview(&mut s, 350);
        let (id, patch) = e.audition.take_job();
        assert_eq!(
            patch,
            point(&e.draft, Position { osc: 6, cutoff: 3 }).unwrap()
        );
        assert_eq!(e.audition.in_flight, 1);
        e.audition.complete_job(id, Ok(()));
        assert!(poll_preview(&mut s, 0).audition.output_requested());
        choose(&mut s, &scope, Position { osc: 8, cutoff: 0 });
        let e = s.forge.editor.as_ref().unwrap();
        let generation = e.audition.generation;
        right(&mut s, &mut tx);
        down(&mut s, &mut tx);
        let e = s.forge.editor.as_mut().unwrap();
        assert_eq!(e.audition.generation, generation);
        assert!(e.compare.restore(&e.draft).unwrap());
        assert!(e.compare.begin(&e.draft).unwrap());
        let new_scope = comparison::key(e);
        choose(&mut s, &new_scope, Position::linked(2));
        right(&mut s, &mut tx);
        let e = s.forge.editor.as_ref().unwrap();
        assert_eq!(
            e.explore.preview(),
            Some(point(&e.draft, Position::linked(2)).unwrap())
        );
        Ok(())
    }

    #[test]
    fn mounted_compare_retires_steps_on_restore_edit_and_stale_press() -> anyhow::Result<()> {
        use rune::{Cx, Env, Runtime};
        let (_dir, s, _) = session()?;
        let doc = s.song.doc().clone();
        let request = s.forge.editor.as_ref().unwrap().draft.request();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| forge::view(s, 600., 420.),
            (600., 420.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        rt.click("forge-compare");
        rt.frame(0.016);
        assert!(rt.find("forge-explore-xy").is_none());
        let e = rt.state.forge.editor.as_mut().unwrap();
        let scope = comparison::key(e);
        let loaded = audition_revision(e);
        rt.click("forge-explore-4");
        rt.frame(0.016);
        let e = rt.state.forge.editor.as_mut().unwrap();
        let middle = audition_revision(e);
        assert_ne!(middle, loaded);
        assert_eq!(middle, audition_revision(e));
        assert_eq!(
            e.explore.preview(),
            Some(point(&e.draft, Position::linked(4)).unwrap())
        );
        assert!(!e.audition.enabled());
        assert_eq!(e.draft.request(), request);
        rt.click("forge-compare-restore");
        rt.frame(0.016);
        let e = rt.state.forge.editor.as_mut().unwrap();
        assert_ne!(audition_revision(e), middle);
        assert!(e.explore.preview().is_none());
        assert_eq!(e.draft.request(), request);
        rt.click("forge-compare");
        rt.frame(0.016);
        choose(&mut rt.state, &scope, Position::linked(5));
        assert!(
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .explore
                .preview()
                .is_none()
        );
        rt.click("forge-explore-8");
        rt.frame(0.016);
        let e = rt.state.forge.editor.as_mut().unwrap();
        let end = audition_revision(e);
        assert!(e.explore.preview().is_some());
        e.draft.set("osc1.level", json!(0.2)).unwrap();
        assert_ne!(audition_revision(e), end);
        assert!(e.explore.preview().is_none() && !e.compare.comparing());
        rt.invalidate();
        rt.frame(0.016);
        rt.click("forge-cancel");
        rt.frame(0.016);
        assert!(rt.state.forge.editor.is_none());
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn xy_cancel_and_release_keep_apply_on_b_and_undo_once() -> anyhow::Result<()> {
        use rune::{Cx, Env, Runtime};
        let (_dir, mut s, target) = session()?;
        let doc = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        let draft = &mut s.forge.editor.as_mut().unwrap().draft;
        draft.set("osc1.pos", json!(0.25)).unwrap();
        let expected = draft.patch().clone();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| forge::view(s, 516., 460.),
            (516., 460.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        rt.click("forge-compare");
        rt.frame(0.016);
        rt.click("forge-explore-4");
        rt.settle_all();
        rt.frame(0.016);
        let [x, y, w, h] = rt.presented("forge-explore-xy").unwrap().0;
        assert_eq!((w, h), (144., 144.));
        let [bx, _, bw, _] = rt.presented("forge-explore-8").unwrap().0;
        assert!(bx + bw <= 516.);
        let e = rt.state.forge.editor.as_mut().unwrap();
        let revision = audition_revision(e);
        for cancel in [true, false] {
            rt.pointer_down(x + 72., y + 72.);
            // The final Up can arrive at a different grid point from Move.
            rt.pointer_move(x + 104., y + 104.);
            rt.frame(0.016);
            assert_eq!(
                audition_revision(rt.state.forge.editor.as_mut().unwrap()),
                revision
            );
            if cancel {
                rt.cancel_pointer();
            } else {
                rt.pointer_up(x + 135., y + 135.);
            }
            rt.frame(0.016);
            let e = rt.state.forge.editor.as_mut().unwrap();
            let at = if cancel {
                Position::linked(4)
            } else {
                Position { osc: 8, cutoff: 0 }
            };
            assert_eq!(audition_revision(e) == revision, cancel);
            assert_eq!(e.explore.preview(), Some(point(&e.draft, at).unwrap()));
            assert_eq!(e.draft.patch(), &expected);
        }
        rt.click("forge-explore-y-Increase");
        rt.frame(0.016);
        let e = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(
            e.explore.preview(),
            Some(point(&e.draft, Position { osc: 8, cutoff: 1 }).unwrap())
        );
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        rt.click("forge-apply");
        rt.frame(0.016);
        assert!(rt.state.forge.editor.is_none(), "{}", rt.state.notice);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let slot = rt
            .state
            .song
            .doc()
            .track(target.track)
            .unwrap()
            .native_instrument()
            .unwrap();
        let applied: Value = serde_json::from_str(&slot.patch_json)?;
        for key in KEYS {
            assert_eq!(applied["set"][key], expected["set"][key]);
        }
        assert_eq!(applied["route"], expected["route"]);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn held_monitor_pcm_matches_uninterrupted_draft_during_comparison() -> anyhow::Result<()> {
        use rizz_engine::forge_studio::{Event, LiveBases, StudioInstrument};
        let (_dir, mut s, target) = session()?;
        let doc = s.song.doc().clone();
        let track = doc.track(target.track).unwrap();
        let prepare = || StudioInstrument::prepare_for_track(track, 48_000, 1024).unwrap();
        let mut reference = prepare();
        let mut monitored = prepare();
        let bases = |s: &Studio| {
            let d = forge::monitor_draft(s).unwrap();
            LiveBases::between(d.original(), d.preview().patch()).unwrap()
        };
        let initial = bases(&s);
        assert_ne!(initial, LiveBases::default());
        reference.set_live_bases(initial);
        let e = s.forge.editor.as_mut().unwrap();
        let revision = e.draft.edit_revision();
        assert!(e.compare.begin(&e.draft).unwrap());
        let scope = comparison::key(e);
        let attack = [Event::NoteOn {
            sample: 0,
            channel: 0,
            pitch: 64,
            note_id: 1,
            velocity: 0.75,
        }];
        let mut compared = 0;
        for step in [0, 4, 8, 1, 7, 0] {
            choose(&mut s, &scope, Position::linked(step));
            let e = s.forge.editor.as_mut().unwrap();
            audition_revision(e);
            assert_eq!(e.explore.preview().is_some(), step != 0);
            assert_eq!(e.draft.edit_revision(), revision);
            assert_eq!(bases(&s), initial);
            monitored.set_live_bases(bases(&s));
            let events: &[Event] = if compared == 0 { &attack } else { &[] };
            let block = |voice: &mut StudioInstrument| {
                let mut pcm = vec![f32::NAN; 2048];
                let (left, right) = pcm.split_at_mut(1024);
                voice.process(events, left, right).unwrap();
                pcm
            };
            let expected = block(&mut reference);
            let actual = block(&mut monitored);
            assert!(actual.iter().any(|x| x.abs() > 1e-5));
            assert!(
                actual
                    .iter()
                    .zip(expected)
                    .all(|(x, y)| x.is_finite() && x.to_bits() == y.to_bits())
            );
            compared += actual.len();
        }
        println!("held draft monitor: {compared} stereo channel samples, one attack");
        Ok(())
    }

    #[test]
    fn cancel_reopen_and_source_change_reject_old_preview() -> anyhow::Result<()> {
        let (_dir, mut s, target) = session()?;
        let mut tx = rune::Tx::default();
        let enter = |s: &mut Studio| {
            let e = s.forge.editor.as_mut().unwrap();
            assert!(e.compare.begin(&e.draft).unwrap());
            comparison::key(e)
        };
        let old = enter(&mut s);
        choose(&mut s, &old, Position::linked(4));
        forge::output_changed(&mut s);
        let e = s.forge.editor.as_mut().unwrap();
        let consumed = audition_revision(e);
        let generation = e.audition.generation;
        forge::poll_audition(&mut s, &mut tx, None);
        let e = s.forge.editor.as_mut().unwrap();
        assert_eq!(audition_revision(e), consumed);
        assert_eq!(e.audition.generation, generation);
        assert!(e.explore.preview().is_some());
        forge::editor::cancel(&mut s, target);
        assert!(s.forge.editor.is_none());
        forge::editor::open(&mut s, target, None);
        s.forge
            .editor
            .as_mut()
            .unwrap()
            .draft
            .set("filter1.cutoff", json!(0.83))
            .unwrap();
        let new = enter(&mut s);
        assert_ne!(old, new);
        choose(&mut s, &old, Position::linked(4));
        assert!(s.forge.editor.as_ref().unwrap().explore.preview().is_none());
        choose(&mut s, &new, Position::linked(2));
        let e = s.forge.editor.as_mut().unwrap();
        let before = audition_revision(e);
        assert!(e.explore.preview().is_some());
        e.audition.claim_test_player();
        s.song.ctl.rename_track(target.track, "Source changed")?;
        forge::poll_audition(&mut s, &mut tx, None);
        choose(&mut s, &new, Position::linked(4));
        let e = s.forge.editor.as_mut().unwrap();
        assert_ne!(audition_revision(e), before);
        assert!(!e.audition.enabled() && !e.audition.output_requested());
        assert!(e.explore.preview().is_none() && !e.compare.comparing());
        Ok(())
    }
}
