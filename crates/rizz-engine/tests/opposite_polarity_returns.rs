//! E29 (#116): two returns fed by the same sources and summed with opposite
//! polarity, compared with an independent f64 linear reference, separately
//! rendered single-return passes and captured stems, plus negative controls.
mod common;

use common::*;
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, Db, DeviceSlot, ParamValues, Track, TrackId};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::f64::consts::FRAC_1_SQRT_2;
use std::hint::black_box;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

const FRAMES: usize = 4096;
const BLOCKS: [usize; 4] = [1, 64, 97, 256];
const LATENCY: usize = 37;
/// Absolute per-sample tolerance against the f64 reference (about -120 dBFS).
const TOLERANCE: f64 = 1e-6;

type Stereo = [f64; 2];

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    /// Send levels in dB, `[source X, source Y]`.
    send_p: [f32; 2],
    send_n: [f32; 2],
    volume_n: f32,
    /// Per-side polarity inversion on Return N.
    invert_n: [bool; 2],
    latency_n: usize,
    /// The linear reference is identically zero.
    null: bool,
}

const MATCHED: Case = Case {
    name: "matched_null",
    send_p: [0.0, -6.0],
    send_n: [0.0, -6.0],
    volume_n: 0.0,
    invert_n: [true, true],
    latency_n: 0,
    null: true,
};

const CASES: [Case; 6] = [
    MATCHED,
    Case {
        name: "matched_null_latency",
        latency_n: LATENCY,
        ..MATCHED
    },
    Case {
        name: "return_n_minus_0.1_db",
        volume_n: -0.1,
        null: false,
        ..MATCHED
    },
    Case {
        name: "x_cancels_y_remains",
        send_p: [0.0, 0.0],
        send_n: [0.0, -6.0],
        null: false,
        ..MATCHED
    },
    Case {
        name: "left_only_inverted",
        invert_n: [true, false],
        null: false,
        ..MATCHED
    },
    Case {
        name: "unequal_sends_latency",
        send_p: [0.0, -12.0],
        send_n: [-3.0, 0.0],
        volume_n: -1.5,
        latency_n: LATENCY,
        null: false,
        ..MATCHED
    },
];

#[derive(Clone, Copy, PartialEq)]
enum Audible {
    Full,
    Returns,
    ReturnP,
    ReturnN,
}

struct Rig {
    p: Proj,
    factory: TestFactory,
    ids: [TrackId; 4],
}

struct Captured {
    master: Vec<[f32; 2]>,
    /// Source X, source Y, Return P, Return N.
    stems: [Vec<[f32; 2]>; 4],
    delays: [usize; 4],
    output_latency: usize,
    allocator_calls: u64,
}

/// Allocates and frees once per callback.
struct AllocatingProc;

impl Processor for AllocatingProc {
    fn params(&self) -> &'static [rizz_core::params::ParamDesc] {
        &[]
    }
    fn set_sample_rate(&mut self, _: u32, _: usize) {}
    fn reset(&mut self) {}
    fn process(&mut self, _: &mut [f32], _: &mut [f32], _: usize, _: &ParamBlock) {
        drop(black_box(Box::new(1u64)));
    }
}

/// Two deterministic stereo programmes with unrelated left and right content.
fn programme() -> [[Vec<f32>; 2]; 2] {
    let tone = |hz: f64, amp: f64| -> Vec<f32> {
        (0..24_000)
            .map(|i| {
                let t = i as f64 / f64::from(SR);
                (amp * (std::f64::consts::TAU * hz * t + 0.3).sin()) as f32
            })
            .collect()
    };
    let noise = |mut state: u32, amp: f32| -> Vec<f32> {
        (0..24_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                amp * (state as f32 / u32::MAX as f32 * 2.0 - 1.0)
            })
            .collect()
    };
    [
        [tone(997.0, 0.25), noise(0x1234_5678, 0.2)],
        [noise(0x9e37_79b9, 0.125), tone(3_001.0, 0.15)],
    ]
}

fn gain_pan(invert: [bool; 2]) -> DeviceSlot {
    builtin(BuiltinKind::GainPan).with_params(
        ParamValues::new()
            .with("phase_invert_l", f32::from(u8::from(invert[0])))
            .with("phase_invert_r", f32::from(u8::from(invert[1]))),
    )
}

fn real_gain_pan() -> Box<dyn Processor> {
    rizz_dsp::create_builtin(BuiltinKind::GainPan).unwrap()
}

fn return_bus(devices: Vec<DeviceSlot>, volume_db: f32, solo: bool) -> Track {
    let base = track(vec![])
        .with_devices(devices.into_iter().map(Arc::new).collect())
        .with_volume_db(Db::new(volume_db).unwrap())
        .unwrap()
        .with_solo(solo);
    Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&base)
    .unwrap()
}

fn build(case: &Case, audible: Audible, allocating: bool) -> Rig {
    let mut p = Proj::new();
    let polarity_p = gain_pan([false; 2]);
    let polarity_n = gain_pan(case.invert_n);
    let tail_n = builtin(BuiltinKind::GainPan);
    let latency = case.latency_n;
    let factory = TestFactory::default()
        .with(polarity_p.id(), real_gain_pan)
        .with(polarity_n.id(), real_gain_pan)
        .with(tail_n.id(), move || {
            if allocating {
                Box::new(AllocatingProc)
            } else {
                Box::new(LatencyProc::new(latency))
            }
        });
    let return_p = p.add_track(return_bus(
        vec![polarity_p],
        0.0,
        matches!(audible, Audible::Returns | Audible::ReturnP),
    ));
    let return_n = p.add_track(return_bus(
        vec![polarity_n, tail_n],
        case.volume_n,
        matches!(audible, Audible::Returns | Audible::ReturnN),
    ));
    let mut add_source = |index: usize, channels: [Vec<f32>; 2]| {
        let media = p.add_media(channels.into());
        let send = |target, db| Send {
            target,
            db,
            tap: Tap::PostFader,
        };
        let source = Patch {
            sends: vec![
                send(return_p, case.send_p[index]),
                send(return_n, case.send_n[index]),
            ],
            ..Default::default()
        }
        .apply(&track(vec![clip(media, 0, BEAT)]))
        .unwrap();
        p.add_track(source)
    };
    let [x, y] = programme();
    let (x, y) = (add_source(0, x), add_source(1, y));
    Rig {
        p,
        factory,
        ids: [x, y, return_p, return_n],
    }
}

fn capture(rig: &Rig, block: usize) -> Captured {
    let plan = Arc::new(rig.p.compile_with(&rig.factory, block));
    let delays = rig.ids.map(|id| plan.post_fader_delay(id).unwrap());
    let output_latency = plan.output_latency();
    let mut renderer = OfflineRenderer::new(plan, block).unwrap();
    let (mut left, mut right) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
    let mut stems: [Vec<[f32; 2]>; 4] = std::array::from_fn(|_| vec![[0.0; 2]; FRAMES]);
    let mut allocator_calls = 0;
    let mut pos = 0;
    while pos < FRAMES {
        let range = pos..pos + block.min(FRAMES - pos);
        let [a, b, c, d] = &mut stems;
        let mut taps = [
            (rig.ids[0], &mut a[range.clone()]),
            (rig.ids[1], &mut b[range.clone()]),
            (rig.ids[2], &mut c[range.clone()]),
            (rig.ids[3], &mut d[range.clone()]),
        ];
        let (result, calls) = alloc_guard::count_allocations(|| {
            renderer.render_taps_block(
                &mut left[range.clone()],
                &mut right[range.clone()],
                &mut taps,
            )
        });
        result.unwrap();
        allocator_calls += calls;
        pos = range.end;
    }
    Captured {
        master: left.into_iter().zip(right).map(|(l, r)| [l, r]).collect(),
        stems,
        delays,
        output_latency,
        allocator_calls,
    }
}

fn capture_clean(case: &Case, audible: Audible, block: usize) -> Captured {
    let got = capture(&build(case, audible, false), block);
    assert_eq!(
        got.allocator_calls, 0,
        "{} block {block}: allocator call in a callback",
        case.name
    );
    assert_eq!(got.output_latency, case.latency_n);
    got
}

/// f64 reference from the documented laws only: source and device centre pan
/// are `1/sqrt(2)` each, send and fader gains are `10^(dB/20)`, a centred
/// return has unity balance and inversion is a factor of -1.
fn reference(case: &Case, include_dry: bool) -> Vec<Stereo> {
    let db = |value: f32| 10f64.powf(f64::from(value) / 20.0);
    let sources = programme();
    let mut out = vec![[0.0; 2]; FRAMES];
    for (frame, sample) in out.iter_mut().enumerate().skip(case.latency_n) {
        for side in 0..2 {
            let polarity = if case.invert_n[side] { -1.0 } else { 1.0 };
            for (index, source) in sources.iter().enumerate() {
                let tap = f64::from(source[side][frame - case.latency_n]) * FRAC_1_SQRT_2;
                let wet =
                    db(case.send_p[index]) + polarity * db(case.send_n[index]) * db(case.volume_n);
                sample[side] += tap * (wet * FRAC_1_SQRT_2 + f64::from(u8::from(include_dry)));
            }
        }
    }
    out
}

fn widen(x: &[[f32; 2]]) -> Vec<Stereo> {
    x.iter().map(|s| s.map(f64::from)).collect()
}

/// Peak absolute difference. A non-finite value on either side is infinite.
fn peak_error(a: &[Stereo], b: &[Stereo]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, |peak, e| {
            if e.is_finite() {
                peak.max(e)
            } else {
                f64::INFINITY
            }
        })
}

fn peak(x: &[Stereo]) -> f64 {
    peak_error(x, &vec![[0.0; 2]; x.len()])
}

fn rms(x: &[Stereo]) -> Stereo {
    [0, 1].map(|side| (x.iter().map(|s| s[side] * s[side]).sum::<f64>() / x.len() as f64).sqrt())
}

fn sum(parts: &[Vec<[f32; 2]>]) -> Vec<[f32; 2]> {
    (0..FRAMES)
        .map(|i| {
            parts
                .iter()
                .fold([0.0; 2], |s, p| [s[0] + p[i][0], s[1] + p[i][1]])
        })
        .collect()
}

fn delayed(x: &[[f32; 2]], delay: usize) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0; 2]; delay];
    out.extend_from_slice(&x[..FRAMES - delay]);
    out
}

fn aligned(captured: &Captured) -> [Vec<[f32; 2]>; 4] {
    std::array::from_fn(|i| delayed(&captured.stems[i], captured.delays[i]))
}

#[test]
fn opposite_polarity_returns_match_linear_reference() {
    assert!(alloc_guard::is_installed());
    for case in &CASES {
        let wet_ref = reference(case, false);
        let full_ref = reference(case, true);
        assert_eq!(peak(&wet_ref) == 0.0, case.null, "{}", case.name);
        // The final output hard-clips at +/-1.0 (SPEC R-RT-03).
        assert!(peak(&full_ref) < 0.9, "{}: no headroom", case.name);
        let mut first: Option<Vec<[f32; 2]>> = None;
        for block in BLOCKS {
            let label = format!("{} block {block}", case.name);
            let returns = capture_clean(case, Audible::Returns, block);
            let full = capture_clean(case, Audible::Full, block);
            let only_p = capture_clean(case, Audible::ReturnP, block);
            let only_n = capture_clean(case, Audible::ReturnN, block);
            assert_eq!(
                returns.delays,
                [case.latency_n, case.latency_n, case.latency_n, 0]
            );

            let got = widen(&returns.master);
            let wet_err = peak_error(&got, &wet_ref);
            let full_err = peak_error(&widen(&full.master), &full_ref);
            let separate_err = peak_error(&got, &widen(&sum(&[only_p.master, only_n.master])));
            let stems = aligned(&returns);
            let stem_err = peak_error(&got, &widen(&sum(&stems[2..])));
            let full_stem_err = peak_error(&widen(&full.master), &widen(&sum(&aligned(&full))));
            let return_peaks = [2, 3].map(|i| peak(&widen(&stems[i])));

            assert!(
                return_peaks.iter().all(|&p| p > 0.1),
                "{label}: silent return"
            );
            assert!(wet_err <= TOLERANCE, "{label}: wet error {wet_err}");
            assert!(full_err <= TOLERANCE, "{label}: full mix error {full_err}");
            assert_eq!(separate_err, 0.0, "{label}: separate passes");
            assert_eq!(stem_err, 0.0, "{label}: return stems");
            assert_eq!(full_stem_err, 0.0, "{label}: full stems");
            if case.null {
                assert_eq!(peak(&got), 0.0, "{label}: residual in a matched null");
            }
            let reference_master = first.get_or_insert_with(|| returns.master.clone());
            assert_eq!(reference_master, &returns.master, "{label}: block variance");

            let (exp_rms, got_rms) = (rms(&wet_ref), rms(&got));
            eprintln!(
                "e29_case case={} block={block} latency={} return_peak_p={:.9} return_peak_n={:.9} exp_peak={:.9} got_peak={:.9} exp_rms_l={:.9} got_rms_l={:.9} exp_rms_r={:.9} got_rms_r={:.9} full_exp_peak={:.9} wet_err={wet_err:.3e} full_err={full_err:.3e} separate_err={separate_err} stem_err={stem_err} full_stem_err={full_stem_err} allocator_calls=0",
                case.name,
                returns.output_latency,
                return_peaks[0],
                return_peaks[1],
                peak(&wet_ref),
                peak(&got),
                exp_rms[0],
                got_rms[0],
                exp_rms[1],
                got_rms[1],
                peak(&full_ref),
            );
            if block == 97 {
                for frame in [100, 1_000, 4_000] {
                    eprintln!(
                        "e29_probe case={} frame={frame} exp_l={:.9} got_l={:.9} exp_r={:.9} got_r={:.9}",
                        case.name,
                        wet_ref[frame][0],
                        got[frame][0],
                        wet_ref[frame][1],
                        got[frame][1],
                    );
                }
            }
        }
    }
}

#[test]
fn negative_controls_reject_polarity_gain_alignment_and_corruption() {
    let block = 97;
    let null_ref = reference(&MATCHED, false);

    // Expected failure size: without inversion the returns double.
    let same_polarity = Case {
        invert_n: [false; 2],
        ..MATCHED
    };
    let doubled = capture_clean(&same_polarity, Audible::Returns, block);
    let polarity_err = peak_error(&widen(&doubled.master), &null_ref);
    let polarity_exp = peak(&reference(&same_polarity, false));
    assert!(polarity_err > 0.25 && (polarity_err - polarity_exp).abs() <= TOLERANCE);

    let trimmed = capture_clean(&CASES[2], Audible::Returns, block);
    let gain_err = peak_error(&widen(&trimmed.master), &null_ref);
    let gain_exp = peak(&reference(&CASES[2], false));
    assert!(gain_err > 1e-3 && (gain_err - gain_exp).abs() <= TOLERANCE);

    let matched = capture_clean(&CASES[1], Audible::Returns, block);
    let mut stems = aligned(&matched);
    assert_eq!(peak(&widen(&sum(&stems[2..]))), 0.0);
    stems[3] = delayed(&stems[3], 1);
    let shift_err = peak(&widen(&sum(&stems[2..])));
    assert!(shift_err > 0.1);
    let uncompensated_err = peak(&widen(&sum(&matched.stems[2..])));
    assert!(uncompensated_err > 0.1);

    let mut corrupt = null_ref.clone();
    corrupt[FRAMES - 1][1] = 2.0 * TOLERANCE;
    let small_err = peak_error(&corrupt, &null_ref);
    assert!(small_err > TOLERANCE);
    corrupt[0][0] = f64::NAN;
    let nan_err = peak_error(&corrupt, &null_ref);
    assert_eq!(nan_err, f64::INFINITY);

    eprintln!(
        "e29_negative tolerance={TOLERANCE:e} same_polarity_exp={polarity_exp:.9} same_polarity_got={polarity_err:.9} minus_0.1_db_exp={gain_exp:.9} minus_0.1_db_got={gain_err:.9} one_frame_shift={shift_err:.9} uncompensated={uncompensated_err:.9} two_tolerance_sample={small_err:.3e} nan={nan_err}"
    );
}

#[test]
fn negative_control_allocation_guard_sees_render_callback() {
    assert!(alloc_guard::is_installed());
    let block = 256;
    let clean = capture(&build(&MATCHED, Audible::Returns, false), block);
    assert_eq!(clean.allocator_calls, 0);

    // One allocation and one deallocation per callback.
    let dirty = capture(&build(&MATCHED, Audible::Returns, true), block);
    let expected = 2 * (FRAMES / block) as u64;
    assert_eq!(dirty.allocator_calls, expected);

    let held = Box::new(1u64);
    let ((), frees) = alloc_guard::count_allocations(|| drop(black_box(held)));
    assert_eq!(frees, 1);
    let rejected = catch_unwind(AssertUnwindSafe(|| {
        assert_no_alloc(|| drop(black_box(Box::new(1u64))));
    }));
    assert!(rejected.is_err());

    eprintln!(
        "e29_alloc_guard clean_calls={} injected_expected={expected} injected_got={} dealloc_only={frees} assert_no_alloc_rejected=1",
        clean.allocator_calls, dirty.allocator_calls
    );
}
