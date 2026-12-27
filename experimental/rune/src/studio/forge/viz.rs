//! Live patch visualizations for the deep editor, rendered from the shared
//! canonical analysis layer. Every curve is analysis only: nothing here owns
//! or shares render-plan state, and frame tables build on workers.

use std::thread::JoinHandle;

#[cfg(feature = "workspace-experimental")]
#[path = "oscillator.rs"]
pub(crate) mod oscillator;

use super::super::Studio;

use rizz_dsp::forge::recipes;
use rizz_vm::forge::Draft;
use rizz_vm::forge::analysis::{EnvelopeShape, LfoShape, Response};
#[path = "wavetable_display.rs"]
mod wavetable_display;
use rizz_vm::forge::control::{Gesture, ScalarControl};
use rizzdaw_rune::design::{CAPTION, Tokens};
use rune::{Color, El, Shape, canvas, col, el, text};
use wavetable_display::Prepared as Frames;

/// Cached curves keyed by the settings that produced them. Frames are
/// expensive enough to build on workers; the rest recompute in place when
/// their descriptor-backed settings change, which only happens on edit.
#[derive(Default)]
pub(super) struct Cache {
    frames: [Option<Frames>; 2],
    workers: [Option<JoinHandle<Frames>>; 2],
    filters: [Option<(Response, Vec<f32>)>; 2],
    envelopes: [Option<(EnvelopeShape, Vec<f32>)>; 3],
    lfos: [Option<LfoPlot>; 4],
}

/// LfoShape carries no equality; the plotted output derives entirely from the
/// shape plus the point count, so identity plus revision is the cache key.
type LfoKey = (usize, u64);
type LfoPlot = (LfoKey, Vec<f32>, Option<Vec<f32>>);

impl Cache {
    /// A frames table is still building: the poll chain must keep waking so
    /// the plot lands without a user gesture.
    pub(super) fn waiting(&self) -> bool {
        self.workers.iter().any(Option::is_some)
    }

    /// Content fingerprint for change detection. Cheap: presence flags and
    /// curve endpoints, not full comparisons — any rebuild moves them.
    fn stamp(&self) -> (u8, [f32; 8]) {
        let mut flags = 0u8;
        let mut ends = [0f32; 8];
        for (i, slot) in self.filters.iter().enumerate() {
            if let Some((_, curve)) = slot {
                flags |= 1 << i;
                ends[i] = curve.first().copied().unwrap_or(0.) + curve.len() as f32;
            }
        }
        for (i, slot) in self.envelopes.iter().enumerate() {
            if let Some((_, samples)) = slot {
                flags |= 1 << (i + 2);
                ends[i + 2] = samples.iter().sum::<f32>() / samples.len().max(1) as f32;
            }
        }
        for (i, slot) in self.lfos.iter().enumerate() {
            if let Some((key, wave, _)) = slot {
                flags |= 1 << (i + 4);
                ends[i + 4] = key.1 as f32 + wave.len() as f32;
            }
        }
        (flags, ends)
    }
}

/// Join finished frame workers before scheduling replacements. A table may
/// have changed again while its bake was running; keep any still-useful bank.
fn reap(cache: &mut Cache, draft: &Draft) -> bool {
    let mut landed = false;
    for i in 0..2 {
        if cache.workers[i]
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(job) = cache.workers[i].take()
        {
            if let Ok(frames) = job.join()
                && frames.matches_table(draft, i + 1)
            {
                cache.frames[i] = Some(frames);
            }
            landed = true;
        }
    }
    landed
}

/// Sync the one visualization the current group displays. Recomputing curves
/// is bounded to the visible group so a knob drag never pays for hidden pages.
pub(super) fn maintain(cache: &mut Cache, draft: &Draft, group: &str) -> bool {
    let before = cache.stamp();
    let landed = reap(cache, draft);
    maintain_inner(cache, draft, group);
    landed || before != cache.stamp()
}

/// Both sources are visible in Play. Reap once before checking either
/// recipe, so a late completion cannot leave the first bank unscheduled.
pub(super) fn maintain_sources(cache: &mut Cache, draft: &Draft) -> bool {
    let landed = reap(cache, draft);
    for group in ["osc1", "osc2"] {
        maintain_inner(cache, draft, group);
    }
    landed
}

fn maintain_inner(cache: &mut Cache, draft: &Draft, group: &str) {
    match group {
        "osc1" | "osc2" => {
            let i = if group == "osc1" { 0 } else { 1 };
            let table = draft
                .value(&format!("{group}.table"))
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            let Some(recipe) = recipes::find(&table) else {
                cache.frames[i] = None;
                return;
            };
            let ready = cache.frames[i]
                .as_ref()
                .is_some_and(|f| f.name == recipe.name);
            if !ready && cache.workers[i].is_none() {
                cache.workers[i] = Some(std::thread::spawn(move || Frames::build(recipe)));
            }
        }
        "filter1" | "filter2" => {
            let n = if group == "filter1" { 1 } else { 2 };
            let i = n - 1;
            let settings = Response::read(draft, n);
            let stale = cache.filters[i]
                .as_ref()
                .is_none_or(|(previous, _)| previous != &settings);
            if stale {
                let curve = settings.curve();
                cache.filters[i] = Some((settings, curve));
            }
        }
        "env1" | "env2" | "env3" => {
            let n = group.trim_start_matches("env").parse().unwrap_or(1);
            let i = n - 1;
            let settings = EnvelopeShape::read(draft, n);
            let stale = cache.envelopes[i]
                .as_ref()
                .is_none_or(|(previous, _)| previous != &settings);
            if stale {
                let samples = settings.samples(192);
                cache.envelopes[i] = Some((settings, samples));
            }
        }
        g if g.starts_with("lfo") => {
            let Ok(n) = g.trim_start_matches("lfo").parse::<usize>() else {
                return;
            };
            if !(1..=4).contains(&n) {
                return;
            }
            let i = n - 1;
            let revision = draft.edit_revision();
            let stale = cache.lfos[i]
                .as_ref()
                .is_none_or(|(key, _, _)| *key != (n, revision));
            if stale {
                if let Some(shape) = LfoShape::read(draft, n) {
                    let wave = shape.waveform(192).unwrap_or_default();
                    // A motionless gate is a flat line at full depth: noise,
                    // not information. Only delay/fade in motion earns ink.
                    let gate = shape.has_gate_motion().then(|| shape.gate(192)).flatten();
                    cache.lfos[i] = Some(((n, revision), wave, gate));
                } else {
                    cache.lfos[i] = None;
                }
            }
        }
        _ => {}
    }
}

/// Deep-editor group index to visualization family. Steps groups edit the
/// same LFO as their parent group, so they share the modulation preview.
pub(super) fn viz_group(section: usize) -> Option<&'static str> {
    Some(match section {
        1 => "osc1",
        2 => "osc2",
        3 => "filter1",
        4 => "filter2",
        5 => "env1",
        6 => "env2",
        7 => "env3",
        8 | 12 => "lfo1",
        9 | 13 => "lfo2",
        10 | 14 => "lfo3",
        11 | 15 => "lfo4",
        _ => return None,
    })
}

fn grid(width: f32, height: f32, color: Color) -> Shape {
    let mut shape = Shape::new().rect([0., 0., width, height], color.alpha(0.16));
    // Center line: zero for bipolar curves, the mid reference for responses.
    shape = shape.rect([0., height * 0.5 - 0.5, width, 1.], color.alpha(0.4));
    shape
}

fn series(samples: &[f32], width: f32, height: f32, bipolar: bool) -> Vec<[f32; 2]> {
    if samples.len() < 2 {
        return Vec::new();
    }
    let last = samples.len() - 1;
    samples
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = i as f32 / last as f32 * width;
            let y = if bipolar {
                height * 0.5 - v.clamp(-1., 1.) * height * 0.46
            } else {
                height - v.clamp(0., 1.) * (height - 4.) - 2.
            };
            [x, y]
        })
        .collect()
}

/// One draggable envelope junction. `xtime`/`ylevel` select which physical
/// parameters the two drag axes write; the horizontal scale is seconds across
/// the full preview width, recomputed from the live draft each move so the
/// mapping stays honest as the shape itself stretches.
fn env_handle(
    target: rizz_vm::forge::Target,
    key_time: Option<&'static str>,
    key_level: Option<&'static str>,
    caption: &'static str,
    (cx, cy): (f32, f32),
    (width, total_s): (f32, f32),
    t: Tokens,
) -> El {
    let dot = el().size(7., 7.).radius(3.5).fill(t.text).child(
        el().size(5., 5.)
            .radius(2.5)
            .fill(t.accent)
            .absolute(1., 1.),
    );
    el().key(format!("forge-env-edit-{}", caption.replace(' ', "-")))
        .role("slider")
        .label(caption)
        .help(
            "Drag horizontally for time, vertically for level where the shape has one.              Arrows adjust; Escape cancels the drag.",
        )
        .focusable(true)
        .focus_ring(1., 1., t.accent)
        .size(18., 18.)
        .absolute(cx - 9., cy - 9.)
        .center()
        .cursor(rune::Cursor::Grab)
        .child(dot.a11y_hidden())
        .on_drag(move |s: &mut Studio, d, tx| {
            let total = total_s.max(0.05);
            let Some(editor) = s.forge.editor.as_mut() else {
                return;
            };
            if d.phase == rune::Phase::Down {
                let time0 = key_time.and_then(|k| editor.draft.plain(k)).unwrap_or(0.) as f32;
                let level0 = key_level.and_then(|k| editor.draft.plain(k)).unwrap_or(0.) as f32;
                editor.viz_grab = [time0, level0];
                return;
            }
            let [time0, level0] = editor.viz_grab;
            if d.cancelled() {
                super::edit(s, target, move |draft| {
                    if let Some(k) = key_time {
                        set_plain(draft, k, time0)?;
                    }
                    if let Some(k) = key_level {
                        set_plain(draft, k, level0)?;
                    }
                    Ok(())
                });
                tx.instant();
                return;
            }
            let seconds = d.dx / width.max(1.) * total;
            let level = -d.dy / 40.;
            super::edit(s, target, move |draft| {
                if let Some(k) = key_time {
                    set_plain(draft, k, time0 + seconds)?;
                }
                if let Some(k) = key_level {
                    set_plain(draft, k, level0 + level)?;
                }
                Ok(())
            });
            tx.instant();
        })
        .on_step(move |s: &mut Studio, delta, _| {
            let Some(k) = key_time else { return };
            step_plain(s, target, k, delta as f32 * 0.02);
        })
}

fn set_plain(draft: &mut Draft, key: &str, plain: f32) -> Result<(), String> {
    let control = ScalarControl::bind(draft, key).ok_or("No such envelope control")?;
    // The shared contract rejects out-of-range writes rather than clamping;
    // direct manipulation expects the control to saturate at its ends instead.
    let d = control.descriptor();
    let plain = plain.clamp(d.min, d.max);
    control
        .apply(draft, Gesture::SetPlain(f64::from(plain)))
        .map(|_| ())
}

fn step_plain(s: &mut Studio, target: rizz_vm::forge::Target, key: &'static str, delta: f32) {
    let current = s
        .forge
        .editor
        .as_ref()
        .and_then(|e| e.draft.plain(key))
        .unwrap_or_default() as f32;
    super::edit(s, target, move |draft| {
        set_plain(draft, key, current + delta)
    });
}

/// Direct-manipulation overlay for an envelope preview: attack peak, decay
/// end (also the sustain level) and the release slope start. Returns the
/// overlayed plot element.
fn env_editable(plot_el: El, draft: &Draft, n: usize, width: f32, height: f32, t: Tokens) -> El {
    let shape = EnvelopeShape::read(draft, n);
    let total = (shape.attack_s + shape.decay_s + EnvelopeShape::PREVIEW_HOLD_S + shape.release_s)
        .max(0.05);
    let fx = |seconds: f32| seconds / total * width;
    let x_attack = fx(shape.attack_s);
    let x_decay = fx(shape.attack_s + shape.decay_s);
    let x_release = fx(shape.attack_s + shape.decay_s + EnvelopeShape::PREVIEW_HOLD_S);
    // Same unipolar mapping as series(): peak sits at y=2, levels scale into
    // the inner height, so the handles sit exactly on the drawn line.
    let y_peak = 2.;
    let y_sustain = height - shape.sustain.clamp(0., 1.) * (height - 4.) - 2.;
    let target = draft.target();
    // Fixed descriptor keys — leaking formatted strings per frame would grow
    // memory unboundedly, so the small static table it is.
    let key = |name: &str| -> &'static str {
        match (n, name) {
            (1, "attack") => "env1.attack",
            (1, "decay") => "env1.decay",
            (1, "sustain") => "env1.sustain",
            (1, "release") => "env1.release",
            (2, "attack") => "env2.attack",
            (2, "decay") => "env2.decay",
            (2, "sustain") => "env2.sustain",
            (2, "release") => "env2.release",
            (3, "attack") => "env3.attack",
            (3, "decay") => "env3.decay",
            (3, "sustain") => "env3.sustain",
            (3, "release") => "env3.release",
            _ => unreachable!("envelope groups are env1..=env3"),
        }
    };
    el().size(width, height)
        .child(plot_el)
        .child(env_handle(
            target,
            Some(key("attack")),
            None,
            "attack time",
            (x_attack, y_peak),
            (width, total),
            t,
        ))
        .child(env_handle(
            target,
            Some(key("decay")),
            Some(key("sustain")),
            "decay time and sustain level",
            (x_decay, y_sustain),
            (width, total),
            t,
        ))
        .child(env_handle(
            target,
            Some(key("release")),
            None,
            "release time",
            (x_release, y_sustain),
            (width, total),
            t,
        ))
}

fn plot(samples: &[f32], width: f32, height: f32, bipolar: bool, color: Color, bg: Color) -> El {
    plot_overlay(samples, None, width, height, bipolar, color, bg)
}

fn plot_overlay(
    samples: &[f32],
    overlay: Option<&[f32]>,
    width: f32,
    height: f32,
    bipolar: bool,
    color: Color,
    bg: Color,
) -> El {
    let mut shape = grid(width, height, bg);
    if let Some(gate) = overlay {
        let points = series(gate, width, height, false);
        if points.len() >= 2 {
            shape = shape.stroke(points, 1., color.alpha(0.45));
        }
    }
    let points = series(samples, width, height, bipolar);
    if points.len() >= 2 {
        shape = shape.stroke(points, 1.6, color);
    }
    canvas(shape.view_box(width, height)).size(width, height)
}

/// The visualization strip for one deep-control group, or nothing when the
/// group has none. Height is owned by the caller's layout budget.
pub(super) fn strip(
    cache: &Cache,
    draft: &Draft,
    group: &str,
    t: Tokens,
    width: f32,
    height: f32,
) -> Option<El> {
    let (plot_el, caption): (El, String) = match group {
        "osc1" | "osc2" => {
            let i = if group == "osc1" { 0 } else { 1 };
            let Some(frames) = cache.frames[i]
                .as_ref()
                .filter(|f| f.matches_table(draft, i + 1))
            else {
                return Some(
                    col()
                        .key(format!("forge-viz-{group}"))
                        .size(width, height)
                        .center()
                        .child(text("Preparing table…").font(CAPTION).color(t.secondary)),
                );
            };
            let x = draft.plain(&format!("{group}.pos")).unwrap_or_default() as f32;
            let samples = frames.samples(x);
            (
                plot(&samples, width, height, true, t.accent, t.text),
                format!("{} — wavetable position {x:.2}", frames.name),
            )
        }
        "filter1" | "filter2" => {
            let i = if group == "filter1" { 0 } else { 1 };
            let (_, curve) = cache.filters[i].as_ref()?;
            // Response is normalized ±36 dB; render through the bipolar map.
            (
                plot(curve, width, height, true, t.accent, t.text),
                "20 Hz – 20 kHz · ±36 dB · small signal at 48 kHz".to_string(),
            )
        }
        "env1" | "env2" | "env3" => {
            let n: usize = group.trim_start_matches("env").parse().ok()?;
            let (_, samples) = cache.envelopes[n - 1].as_ref()?;
            let base = plot(samples, width, height, false, t.accent, t.text);
            (
                env_editable(base, draft, n, width, height, t),
                "Gate on · hold · release preview · drag the points".to_string(),
            )
        }
        g if g.starts_with("lfo") => {
            let n: usize = g.trim_start_matches("lfo").parse().ok()?;
            let (_, wave, gate) = cache.lfos.get(n - 1)?.as_ref()?;
            if wave.len() < 2 {
                return None;
            }
            // Bipolar LFOs span ±1, unipolar 0..1; the waveform samples carry
            // the sign already, so always plot through the symmetric map. The
            // faint overlay is the delay/fade gate when either is in motion.
            (
                plot_overlay(wave, gate.as_deref(), width, height, true, t.accent, t.text),
                if gate.is_some() {
                    "Two-bar preview at 120 BPM · faint line is delay/fade".to_string()
                } else {
                    "Two-bar preview at 120 BPM".to_string()
                },
            )
        }
        _ => return None,
    };
    let a11y = match group {
        g if g.starts_with("osc") => format!("{} waveform preview", group),
        g if g.starts_with("filter") => format!("{} frequency response", group),
        g if g.starts_with("env") => format!("{} envelope preview", group),
        _ => format!("{} modulation preview", group),
    };
    Some(
        col()
            .key(format!("forge-viz-{group}"))
            .gap(2.)
            .child(
                el().size(width, height)
                    .child(plot_el)
                    .label(a11y)
                    .help("Canonical analysis rendered from the draft settings; edits redraw it."),
            )
            .child(text(caption).font(CAPTION).color(t.secondary)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{DeviceId, TrackId};
    use rizz_vm::forge::Target;
    use serde_json::json;

    fn draft() -> Draft {
        Draft::new(
            Target {
                track: TrackId::new(),
                slot: DeviceId::new(),
                revision: 1,
            },
            json!({"version": 1, "set": {
                "filter1.mode": "low", "filter1.cutoff": 0.5,
                "osc1.table": "Basic", "osc2.table": "Basic", "env1.attack": 0.01,
                "lfo1.shape": "sine", "lfo1.sync": "free", "lfo1.origin": "free",
                "lfo1.bipolar": true,
            }}),
        )
        .expect("valid patch")
    }

    #[test]
    fn play_reaps_both_sources_and_stops_invalidating_when_ready() {
        let d = draft();
        let mut cache = Cache::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        assert!(!maintain_sources(&mut cache, &d));
        assert!(cache.waiting());
        let mut changed = false;
        while cache.waiting() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(4));
            changed |= maintain_sources(&mut cache, &d);
        }
        assert!(changed);
        assert!(cache.frames.iter().all(Option::is_some));
        assert!(!maintain_sources(&mut cache, &d));
        assert!(!cache.waiting());
    }

    #[test]
    fn group_mapping_covers_every_visual_family() {
        assert_eq!(viz_group(1), Some("osc1"));
        assert_eq!(viz_group(3), Some("filter1"));
        assert_eq!(viz_group(7), Some("env3"));
        assert_eq!(viz_group(8), Some("lfo1"));
        assert_eq!(viz_group(12), Some("lfo1"), "steps edit the same LFO");
        assert_eq!(viz_group(0), None, "voice has no visualization");
        assert_eq!(viz_group(16), None, "macros have none either");
    }

    #[test]
    fn filter_curve_rebuilds_only_when_settings_move() {
        let mut cache = Cache::default();
        let d = draft();
        maintain(&mut cache, &d, "filter1");
        let first = cache.filters[0].clone().expect("curve cached");
        maintain(&mut cache, &d, "filter1");
        let second = cache.filters[0].clone().expect("still cached");
        assert_eq!(first.1, second.1, "unchanged settings keep the curve");

        let mut edited = draft();
        edited
            .set("filter1.cutoff", json!(0.9))
            .expect("valid wire value");
        maintain(&mut cache, &edited, "filter1");
        let moved = cache.filters[0].clone().expect("rebuilt");
        assert_ne!(first.1, moved.1, "cutoff movement redraws the response");
    }

    #[test]
    fn envelope_samples_follow_attack_time() {
        let mut cache = Cache::default();
        let d = draft();
        maintain(&mut cache, &d, "env1");
        let calm = cache.envelopes[0].clone().expect("envelope cached").1;
        assert_eq!(calm.len(), 192);
        assert!(calm.iter().any(|&v| v > 0.5), "the shape opens");

        let mut edited = draft();
        edited.set("env1.attack", json!(0.9)).expect("settable");
        maintain(&mut cache, &edited, "env1");
        let slow = cache.envelopes[0].clone().expect("rebuilt").1;
        assert_ne!(calm, slow, "longer attack reshapes the preview");
    }

    #[test]
    fn lfo_waveform_renders_through_the_canonical_modulator() {
        let mut cache = Cache::default();
        let d = draft();
        maintain(&mut cache, &d, "lfo1");
        let (_, wave, gate) = cache.lfos[0].clone().expect("lfo cached");
        assert!(wave.len() >= 2, "waveform plotted");
        assert!(gate.is_none(), "no delay or fade means no overlay");
    }

    #[test]
    fn strip_is_absent_without_data_and_present_after_maintain() {
        let mut cache = Cache::default();
        let d = draft();
        let t = rizzdaw_rune::design::Direction::Instrument.tokens();
        assert!(strip(&cache, &d, "filter1", t, 400., 56.).is_none());
        maintain(&mut cache, &d, "filter1");
        assert!(strip(&cache, &d, "filter1", t, 400., 56.).is_some());
    }
}
