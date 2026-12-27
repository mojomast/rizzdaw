//! MAN-UI-J: offline A/B parameter morph. Each point is a detached Forge v1
//! preview of the same note, not an edit to a session or a live DSP ramp.

use rizz_core::{ConstantTempoMap, DeviceId, TempoBpm, TrackId};
use rizz_engine::{forge_node::ForgeNode, forge_patch::RecipeBanks, forge_score::CompiledNote};
use rizz_vm::forge::{Draft, Target};
use serde_json::{Value, json};

const CONTROLS: [&str; 3] = ["osc1.pos", "osc1.level", "filter1.cutoff"];

// Compare everything except the three supported continuous controls. This
// keeps even inactive tables, route depths, rate patterns and metadata fixed.
fn fixed_patch(draft: &Draft) -> Value {
    let mut patch = draft.patch().clone();
    let set = patch["set"].as_object_mut().expect("validated Forge draft");
    for key in CONTROLS {
        set.remove(key);
    }
    patch
}

fn morph(a: &Draft, b: &Draft, t: f64) -> Result<Draft, String> {
    if !(0.0..=1.0).contains(&t) {
        return Err("Morph position must be finite and within 0..=1".into());
    }
    if a.target() != b.target() || fixed_patch(a) != fixed_patch(b) {
        return Err("Forge snapshots differ outside the morph controls".into());
    }
    // Preserve exact endpoint representation, including absent overrides.
    if t == 0.0 || t == 1.0 {
        let source = if t == 0.0 { a } else { b };
        return Draft::new(source.target(), source.patch().clone());
    }
    let mut point = Draft::new(a.target(), a.patch().clone())?;
    for key in CONTROLS {
        // Draft resolves implicit defaults and validates the normalized wire
        // domain. Equal travel on cutoff is logarithmic in physical Hz.
        let wire = |d: &Draft| d.value(key).and_then(|v| v.as_f64()).ok_or(key);
        let (x, y) = (wire(a)?, wire(b)?);
        point.set(key, json!((x + t * (y - x)).clamp(x.min(y), x.max(y))))?;
    }
    Ok(point)
}

fn snapshots() -> (Draft, Draft) {
    let target = Target {
        track: TrackId::new(),
        slot: DeviceId::new(),
        revision: 1,
    };
    let a = Draft::new(
        target,
        json!({
            "version": 1,
            "set": {
                "osc1.table": "Basic", "osc1.level": 0.75,
                "routing": "serial", "filter1.mode": "low", "filter1.cutoff": 0.25
            },
            "route": [{"slot": 1, "source": "velocity", "dest": "filter1.cutoff", "depth": 0.0625}]
        }),
    )
    .unwrap();
    let mut b = Draft::new(target, a.patch().clone()).unwrap();
    b.set("osc1.pos", json!(1.0)).unwrap();
    b.set("osc1.level", json!(0.25)).unwrap();
    b.set("filter1.cutoff", json!(0.75)).unwrap();
    (a, b)
}

const FRAMES: usize = 6144;

fn render(banks: &mut RecipeBanks, point: &Draft) -> Vec<f32> {
    let bytes = point.preview().to_bounded_json().unwrap();
    let patch = banks.bind(std::str::from_utf8(&bytes).unwrap()).unwrap();
    let map = ConstantTempoMap::new(TempoBpm::DEFAULT, super::audition::RATE).unwrap();
    let note = CompiledNote {
        start: 0,
        off: 4800,
        note_tick: 0,
        lane: 0,
        key: 45,
        velocity: 100,
    };
    let mut node = ForgeNode::prepare(map, patch, &[note]).unwrap();
    let mut audio = vec![f32::NAN; 2 * FRAMES];
    let (left, right) = audio.split_at_mut(FRAMES);
    let positions: Vec<_> = (0..FRAMES as i64).collect();
    for ((l, r), at) in left
        .chunks_mut(2048)
        .zip(right.chunks_mut(2048))
        .zip(positions.chunks(2048))
    {
        node.render(at, l, r);
    }
    assert_eq!(node.invalid_samples(), 0, "Forge sanitized invalid samples");
    assert!(audio.iter().all(|x| x.is_finite()));
    audio
}

fn rms(samples: impl Iterator<Item = f32>) -> f64 {
    (samples.map(|x| f64::from(x).powi(2)).sum::<f64>() / (2 * FRAMES) as f64).sqrt()
}

#[test]
fn render_sweep_matches_endpoints_and_changes_audio() {
    let (a, b) = snapshots();
    let mut banks = RecipeBanks::default();
    let dry_a = render(&mut banks, &a);
    let dry_b = render(&mut banks, &b);
    let mut previous: Option<Vec<f32>> = None;
    for step in 0..=8 {
        let t = f64::from(step) / 8.0;
        let point = morph(&a, &b, t).unwrap();
        assert_eq!(fixed_patch(&point), fixed_patch(&a));
        assert_eq!(point.plain("osc1.pos"), Some(t));
        assert_eq!(point.plain("osc1.level"), Some(0.75 - t / 2.0));
        let hz = point.plain("filter1.cutoff").unwrap();
        assert!((hz - 20.0 * 1000_f64.powf(0.25 + t / 2.0)).abs() < 1e-8);

        let audio = render(&mut banks, &point);
        let level = rms(audio.iter().copied());
        let peak = audio.iter().fold(0_f32, |p, x| p.max(x.abs()));
        assert!(level > 1e-5, "silent at {t}");
        let delta = previous
            .as_ref()
            .map(|last| rms(audio.iter().zip(last).map(|(x, y)| x - y)));
        println!("t={t:.3} cutoff={hz:.2}Hz rms={level:.6} peak={peak:.6} adjacent_rms={delta:?}");
        if let Some(delta) = delta {
            assert!(delta > 1e-5, "negligible signal change at {t}");
        }
        if step == 0 || step == 8 {
            let (snapshot, reference) = if step == 0 {
                (&a, &dry_a)
            } else {
                (&b, &dry_b)
            };
            assert_eq!(point.patch(), snapshot.patch());
            assert!(
                audio
                    .iter()
                    .zip(reference)
                    .all(|(x, y)| x.to_bits() == y.to_bits())
            );
        } else if step == 4 {
            let crossfade = dry_a.iter().zip(&dry_b).map(|(x, y)| (x + y) * 0.5);
            let residual = rms(audio.iter().zip(crossfade).map(|(x, mix)| x - mix));
            println!("midpoint minus audio crossfade rms={residual:.6}");
            assert!(residual > 1e-5);
        }
        previous = Some(audio);
    }
}

#[test]
fn refuses_incompatible_snapshots_even_at_endpoints() {
    let (a, b) = snapshots();
    let mut stale = b.target();
    stale.revision += 1;
    let other = Draft::new(stale, b.patch().clone()).unwrap();
    assert!(morph(&a, &other, 0.5).is_err());
    for (path, replacement) in [
        ("/route/0/source", json!("wheel")),
        ("/route/0/dest", json!("osc1.pos")),
        ("/set/routing", json!("parallel")),
        ("/set/osc1.table", json!("Felt Tooth")),
        ("/set/filter1.mode", json!("high")),
    ] {
        let mut patch = b.patch().clone();
        *patch.pointer_mut(path).unwrap() = replacement;
        let other = Draft::new(b.target(), patch).unwrap();
        for t in [0.0, 0.5, 1.0] {
            assert!(morph(&a, &other, t).is_err(), "accepted {path} at {t}");
        }
    }
}

#[test]
fn refuses_extrapolation_and_nonfinite_positions() {
    let (a, b) = snapshots();
    for t in [-0.01, 1.01, f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
        assert!(morph(&a, &b, t).is_err(), "accepted {t}");
    }
}
