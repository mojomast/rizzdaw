//! V4: absolute-time modulation shared by instruments and effects.
use crate::forge::Seed;
use crate::motion::division::Division;

#[derive(Clone, Copy)]
pub enum Shape {
    Sine,
    Triangle,
    SawUp,
    SawDown,
    Square,
    Pulse,
    Hold,
    SmoothRandom,
    Steps,
}
#[derive(Clone, Copy)]
pub enum Origin {
    Transport,
    Note,
    Free,
}
#[derive(Clone, Copy)]
pub enum Rate {
    FreeHz(f64),
    Sync(Division),
}
#[derive(Clone)]
pub struct LfoParams {
    pub shape: Shape,
    pub rate: Rate,
    pub fine: f64,
    pub phase_deg: f64,
    pub origin: Origin,
    pub delay_bars: f64,
    pub fade_bars: f64,
    pub bipolar: bool,
    pub width: f32,
    pub steps: [(f32, f32); 32],
    pub count: u8,
}
#[derive(Clone, Copy)]
pub struct Frame {
    pub absolute: i64,
    pub sample_rate: u32,
}

/// M7 resolves at most 32 rate steps to this constant-size input. Includes
/// origin, fine, phase offset and grid rounding; hold repeats the same value.
#[derive(Clone, Copy)]
pub struct PatternPhase {
    pub cycle: i64,
    pub fraction: f64,
}

#[derive(Clone, Copy)]
pub struct Clock {
    pub tick: f64,
    /// None for exact musical queries. For rendering, switch grid edges on
    /// their rounded absolute frame even if `tick` is slightly earlier.
    pub frame: Option<Frame>,
    pub pattern: Option<PatternPhase>,
    pub bpm: f64,
    pub voice_start: i64,
    pub seed: Seed,
}
pub trait Modulator {
    fn value(time: Clock, params: &LfoParams) -> f32;
}
pub struct Lfo;

impl Rate {
    /// Musical period in 960-PPQ ticks at `bpm`, using the same clamps as the
    /// canonical modulator. Pure calculation; no render state.
    pub fn period_ticks(self, bpm: f64) -> f64 {
        let bpm = normalized_bpm(bpm);
        let seconds_per_tick = 60.0 / (bpm * 960.0);
        match self {
            Rate::FreeHz(hz) => {
                let hz = clamp_finite(hz, 1.0, 0.01, 40.0);
                1.0 / (hz * seconds_per_tick)
            }
            Rate::Sync(division) => division.ticks() as f64,
        }
    }
}

fn normalized_bpm(bpm: f64) -> f64 {
    if bpm.is_finite() && bpm > 0.0 {
        bpm.clamp(20.0, 999.0)
    } else {
        120.0
    }
}

const BARS_TICKS: f64 = 4.0 * 960.0;
const STREAM_HOLD: u64 = 1;
const STREAM_SMOOTH: u64 = 2;

impl Modulator for Lfo {
    fn value(time: Clock, params: &LfoParams) -> f32 {
        if !time.tick.is_finite() {
            return 0.0;
        }
        let fine = clamp_finite(params.fine, 1.0, 0.5, 2.0);
        let bpm = normalized_bpm(time.bpm);
        let phase_offset = clamp_finite(params.phase_deg, 0.0, 0.0, 360.0) / 360.0;
        let anchor = match params.origin {
            Origin::Transport => 0.0,
            Origin::Note => time.seed.note_tick as f64,
            Origin::Free => time.voice_start as f64,
        };
        let period = params.rate.period_ticks(bpm);

        let (cycle, frac) = if let Some(pattern) = time.pattern {
            let fraction = if pattern.fraction.is_finite() {
                pattern.fraction
            } else {
                0.0
            };
            let (delta, frac) = split_phase(fraction);
            (pattern.cycle.wrapping_add(delta), frac)
        } else {
            let raw = (time.tick - anchor) * fine / period + phase_offset;
            if !raw.is_finite() {
                return 0.0;
            }
            let snapped = snap_phase(raw, params, time, anchor, period / fine, bpm, phase_offset);
            split_phase(snapped)
        };

        let signed = match params.shape {
            Shape::Sine => (std::f64::consts::TAU * frac).sin(),
            Shape::Triangle => {
                if frac < 0.5 {
                    -1.0 + 4.0 * frac
                } else {
                    3.0 - 4.0 * frac
                }
            }
            Shape::SawUp => -1.0 + 2.0 * frac,
            Shape::SawDown => 1.0 - 2.0 * frac,
            Shape::Square => {
                if frac < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            Shape::Pulse => {
                let width = clamp_finite(f64::from(params.width), 0.5, 0.01, 0.99);
                if frac < width { 1.0 } else { -1.0 }
            }
            Shape::Hold => random_signed(time.seed, STREAM_HOLD, cycle),
            Shape::SmoothRandom => {
                let a = random_signed(time.seed, STREAM_SMOOTH, cycle);
                let b = random_signed(time.seed, STREAM_SMOOTH, cycle.wrapping_add(1));
                let t = frac * frac * (3.0 - 2.0 * frac);
                a + (b - a) * t
            }
            Shape::Steps => {
                if time.pattern.is_some() {
                    step_value_fraction(params, frac)
                } else {
                    step_value_at_tick(params, time, anchor, period, fine, phase_offset)
                }
            }
        };
        let signed = signed.clamp(-1.0, 1.0);

        let depth = Self::depth_gate(time, params, anchor, bpm);
        let mapped = if params.bipolar {
            signed
        } else {
            (signed + 1.0) * 0.5
        };
        let out = (mapped * depth).clamp(-1.0, 1.0) as f32;
        if out.is_finite() { out } else { 0.0 }
    }
}

impl Lfo {
    /// Canonical delay/fade depth at one musical time. This is analysis-safe
    /// pure calculation shared by rendering and visual previews.
    pub fn depth_gate(time: Clock, params: &LfoParams, anchor: f64, bpm: f64) -> f64 {
        let elapsed = time.tick - anchor;
        let delay = clamp_finite(params.delay_bars, 0.0, 0.0, 4.0);
        let fade = clamp_finite(params.fade_bars, 0.0, 0.0, 4.0);
        let delay_ticks = delay * BARS_TICKS;
        let fade_ticks = fade * BARS_TICKS;
        let gate_open = if let Some(frame) = time.frame {
            if frame.sample_rate > 0 && time.bpm.is_finite() && (20.0..=999.0).contains(&time.bpm) {
                let gate_tick = anchor + delay_ticks;
                // Tick zero rounds to frame zero at every valid rate and tempo.
                // Zero delay alone is insufficient for a nonzero note anchor.
                if gate_tick == 0. {
                    frame.absolute >= 0
                } else {
                    reached_frame(frame, bpm, gate_tick, 1.)
                }
            } else {
                elapsed >= delay_ticks
            }
        } else {
            elapsed >= delay_ticks
        };
        if !gate_open {
            0.0
        } else if fade_ticks <= 0.0 {
            1.0
        } else {
            ((elapsed - delay_ticks) / fade_ticks).clamp(0.0, 1.0)
        }
    }
}

fn clamp_finite(value: f64, fallback: f64, min: f64, max: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

fn sat_i64(value: f64) -> i64 {
    if !value.is_finite() {
        return 0;
    }
    value.clamp(i64::MIN as f64, i64::MAX as f64) as i64
}

fn split_phase(phase: f64) -> (i64, f64) {
    if !phase.is_finite() {
        return (0, 0.0);
    }
    let floor = phase.floor();
    let frac = phase - floor;
    let mut cycle = sat_i64(floor);
    if !frac.is_finite() || frac <= 0.0 {
        (cycle, 0.0)
    } else if frac >= 1.0 {
        cycle = cycle.wrapping_add(1);
        (cycle, 0.0)
    } else {
        (cycle, frac)
    }
}

/// Compare tick_num / tick_den against the far half-frame without dividing.
/// At equality half-away rounding includes the edge only for negative frames.
fn reached_frame(frame: Frame, bpm: f64, tick_num: f64, tick_den: f64) -> bool {
    // Every binary64 BPM in [20,999] is an integer multiple of 2^-48.
    // Reduce 960 / 60 / 2 to 8 before scaling. Keep the exact integer
    // grid (including fractional steps) through the comparison, as in core.
    const SCALE: i128 = 1 << 48;
    if tick_num.fract() == 0. && tick_den.fract() == 0. {
        let lhs = (tick_num as i128).checked_mul(i128::from(frame.sample_rate) * SCALE);
        let rhs = (2 * i128::from(frame.absolute) + 1)
            .checked_mul((bpm * SCALE as f64) as i128 * 8 * tick_den as i128);
        if let (Some(lhs), Some(rhs)) = (lhs, rhs) {
            return lhs < rhs || (lhs == rhs && frame.absolute < 0);
        }
    }
    // Non-grid modulation or positions beyond the integer product range.
    let frames = tick_num * f64::from(frame.sample_rate) / (16. * bpm * tick_den);
    frame.absolute >= frames.round() as i64
}

/// Promote the phase to a grid boundary whose rounded absolute frame has been
/// reached even though the inverse-mapped fractional tick is still slightly
/// earlier. Only discrete shapes need this; continuous shapes use the tick.
fn snap_phase(
    raw: f64,
    params: &LfoParams,
    time: Clock,
    anchor: f64,
    ticks_per_cycle: f64,
    bpm: f64,
    phase_offset: f64,
) -> f64 {
    let Some(frame) = time.frame else {
        return raw;
    };
    if frame.sample_rate == 0 || !time.bpm.is_finite() || !(20.0..=999.0).contains(&time.bpm) {
        return raw;
    }
    let width = clamp_finite(f64::from(params.width), 0.5, 0.01, 0.99);
    let mut effective = raw;
    let mut consider = |boundary_offset: f64| {
        let q = raw - boundary_offset;
        let mut k = q.floor();
        let mut candidate = k + boundary_offset;
        if candidate < raw {
            k += 1.0;
            candidate = k + boundary_offset;
        }
        if candidate > raw && candidate.is_finite() {
            let boundary_tick = anchor + (candidate - phase_offset) * ticks_per_cycle;
            if reached_frame(frame, bpm, boundary_tick, 1.) && candidate > effective {
                effective = candidate;
            }
        }
    };
    match params.shape {
        Shape::Square => {
            consider(0.0);
            consider(0.5);
        }
        Shape::Pulse => {
            consider(0.0);
            consider(width);
        }
        Shape::Hold => consider(0.0),
        Shape::Sine
        | Shape::Triangle
        | Shape::SawUp
        | Shape::SawDown
        | Shape::SmoothRandom
        | Shape::Steps => {}
    }
    effective
}

fn step_table_value(params: &LfoParams, index: usize, local: f64) -> f64 {
    let count = usize::from(params.count.clamp(2, 32));
    let index = index.min(count - 1);
    let local = local.clamp(0.0, 1.0);
    let (cur, glide) = params.steps[index];
    let cur = clamp_finite(f64::from(cur), 0.0, -1.0, 1.0);
    let next = clamp_finite(
        f64::from(params.steps[(index + 1) % count].0),
        0.0,
        -1.0,
        1.0,
    );
    let glide = clamp_finite(f64::from(glide), 0.0, 0.0, 1.0);
    if glide > 0.0 && local > 1.0 - glide {
        let t = (local - (1.0 - glide)) / glide;
        cur + (next - cur) * t
    } else {
        cur
    }
}

/// Select the step directly from fractional phase without reconstructing the
/// index from `frac * count`, which can round just below an exact boundary.
fn step_value_fraction(params: &LfoParams, frac: f64) -> f64 {
    let count = usize::from(params.count.clamp(2, 32));
    let frac = frac.clamp(0.0, 1.0);
    let mut index = ((frac * count as f64).floor() as usize).min(count - 1);
    if index + 1 < count {
        let boundary = (index + 1) as f64 / count as f64;
        if frac >= boundary {
            index += 1;
        }
    }
    let local = ((frac - index as f64 / count as f64) * count as f64).clamp(0.0, 1.0);
    step_table_value(params, index, local)
}

/// Keep the selected integer step separate from the local fractional phase.
/// Boundary ticks are compared directly and may be promoted by the rounded
/// absolute frame, so exact and snapped step edges select the new step.
fn step_value_at_tick(
    params: &LfoParams,
    time: Clock,
    anchor: f64,
    period: f64,
    fine: f64,
    phase_offset: f64,
) -> f64 {
    let count = usize::from(params.count.clamp(2, 32));
    let denominator = fine * count as f64;
    let offset = phase_offset * count as f64;
    let numerator = |index: i64| anchor * denominator + (index as f64 - offset) * period;
    let frame_allowed = time.frame.filter(|frame| {
        frame.sample_rate > 0 && time.bpm.is_finite() && (20.0..=999.0).contains(&time.bpm)
    });
    let reached = |index: i64| {
        let num = numerator(index);
        if let Some(frame) = frame_allowed {
            reached_frame(frame, time.bpm, num, denominator)
        } else {
            time.tick >= num / denominator
        }
    };
    let approximate = (time.tick - anchor) * denominator / period + offset;
    let mut selected = if approximate.is_finite() {
        sat_i64(approximate.floor())
    } else {
        0
    };
    for _ in 0..4 {
        if reached(selected.wrapping_add(1)) {
            selected = selected.wrapping_add(1);
        } else if !reached(selected) {
            selected = selected.wrapping_sub(1);
        } else {
            break;
        }
    }
    let start = numerator(selected) / denominator;
    let next = numerator(selected.wrapping_add(1)) / denominator;
    let local = if start.is_finite() && next.is_finite() && next > start {
        ((time.tick - start) / (next - start)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let index = selected.rem_euclid(count as i64) as usize;
    step_table_value(params, index, local)
}

fn splitmix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn random_signed(seed: Seed, stream: u64, index: i64) -> f64 {
    let mut z = seed.note_tick as u64;
    z ^= (u64::from(seed.key)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z ^= stream.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15u64.wrapping_mul((index as u64).wrapping_add(1)));
    let h = splitmix64(z);
    let u = (h >> 40) as f64 / 16_777_216.0;
    u * 2.0 - 1.0
}

#[cfg(test)]
fn triplet_square() -> LfoParams {
    use crate::motion::division::Feel;
    LfoParams {
        shape: Shape::Square,
        rate: Rate::Sync(Division::new(8, Feel::Triplet).unwrap()),
        fine: 1.,
        phase_deg: 0.,
        origin: Origin::Transport,
        delay_bars: 0.,
        fade_bars: 0.,
        bipolar: true,
        width: 0.5,
        steps: [(0., 0.); 32],
        count: 2,
    }
}

#[test]
fn v4_triplet_square_grid_and_seek() {
    let p = triplet_square();
    for (tick, expected) in [
        (159.99, 1.),
        (160., -1.),
        (319.99, -1.),
        (320., 1.),
        (160., -1.),
    ] {
        let time = Clock {
            tick,
            frame: None,
            pattern: None,
            bpm: 140.,
            voice_start: 57,
            seed: Seed {
                note_tick: 57,
                key: 60,
            },
        };
        assert_eq!(Lfo::value(time, &p), expected, "tick {tick}");
    }
}

#[test]
fn v4_triplet_edges_follow_rounded_project_frames() {
    let p = triplet_square();
    // Absolute ticks 160, 320, 480 round to frames 3429, 6857, 10286.
    for (absolute, expected) in [
        (3428, 1.),
        (3429, -1.),
        (6856, -1.),
        (6857, 1.),
        (10285, 1.),
        (10286, -1.),
    ] {
        let clock = Clock {
            tick: absolute as f64 * 140. * 960. / (60. * 48000.),
            frame: Some(Frame {
                absolute,
                sample_rate: 48000,
            }),
            pattern: None,
            bpm: 140.,
            voice_start: 0,
            seed: Seed {
                note_tick: 0,
                key: 60,
            },
        };
        assert_eq!(Lfo::value(clock, &p), expected, "frame {absolute}");
    }
}

#[test]
fn v4_uses_resolved_pattern_phase_instead_of_current_rate() {
    let p = triplet_square();
    for tick in [1920., 2240., 1920.] {
        let clock = Clock {
            tick,
            frame: None,
            pattern: Some(PatternPhase {
                cycle: 3,
                fraction: 0.75,
            }),
            bpm: 140.,
            voice_start: 0,
            seed: Seed {
                note_tick: 0,
                key: 60,
            },
        };
        assert_eq!(Lfo::value(clock, &p), -1.);
    }
}

// The standalone Forge harness also loads this file via #[path].
#[cfg(test)]
#[path = "lfo/gate_oracle.rs"]
mod gate_oracle;

#[cfg(test)]
fn base_params(shape: Shape) -> LfoParams {
    use crate::motion::division::Feel;
    LfoParams {
        shape,
        rate: Rate::Sync(Division::new(1, Feel::Straight).unwrap()),
        fine: 1.,
        phase_deg: 0.,
        origin: Origin::Transport,
        delay_bars: 0.,
        fade_bars: 0.,
        bipolar: true,
        width: 0.5,
        steps: [(0., 0.); 32],
        count: 2,
    }
}

#[cfg(test)]
fn at(tick: f64) -> Clock {
    Clock {
        tick,
        frame: None,
        pattern: None,
        bpm: 140.,
        voice_start: 0,
        seed: Seed {
            note_tick: 0,
            key: 60,
        },
    }
}

#[test]
fn v4_triplet_period_is_320_ticks() {
    let p = triplet_square();
    let Rate::Sync(division) = p.rate else {
        unreachable!();
    };
    assert_eq!(division.ticks(), 320);
    assert_eq!(division.ticks() * 3, 960); // 1/3 beat
    for (tick, expected) in [
        (0., 1.),
        (159.99, 1.),
        (160., -1.),
        (319.99, -1.),
        (320., 1.),
        (480., -1.),
    ] {
        assert_eq!(Lfo::value(at(tick), &p), expected, "tick {tick}");
    }
}

#[test]
fn v4_phase_at_tick_equals_after_seek() {
    let mut p = base_params(Shape::Sine);
    p.rate = Rate::Sync(Division::new(8, crate::motion::division::Feel::Triplet).unwrap());
    let ticks = [-17.25, 0., 41.7, 320., 777.125, 1920.5];
    let before: Vec<f32> = ticks.iter().map(|&t| Lfo::value(at(t), &p)).collect();
    // Query unrelated positions between reads: the LFO holds no state.
    for &noise in &[99999., -123.4, 5000.] {
        let _ = Lfo::value(at(noise), &p);
    }
    let after: Vec<f32> = ticks.iter().map(|&t| Lfo::value(at(t), &p)).collect();
    assert_eq!(before, after);
}

#[test]
fn v4_square_transitions_exactly_on_grid_and_pulse_width() {
    let square = base_params(Shape::Square);
    for tick in [0., 1919.999, 1920.] {
        assert_eq!(
            Lfo::value(at(tick), &square),
            if tick < 1920. { 1. } else { -1. }
        );
    }
    assert_eq!(Lfo::value(at(3839.999), &square), -1.);
    assert_eq!(Lfo::value(at(3840.), &square), 1.);
    let mut pulse = base_params(Shape::Pulse);
    pulse.width = 0.25;
    for (tick, expected) in [
        (0., 1.),
        (959.999, 1.),
        (960., -1.),
        (3839.999, -1.),
        (3840., 1.),
    ] {
        assert_eq!(Lfo::value(at(tick), &pulse), expected, "tick {tick}");
    }
    pulse.bipolar = false;
    assert_eq!(Lfo::value(at(0.), &pulse), 1.);
    assert_eq!(Lfo::value(at(960.), &pulse), 0.);
}

#[test]
fn v4_hold_sequence_repeatable_for_note_tick() {
    let mut p = base_params(Shape::Hold);
    p.origin = Origin::Note;
    p.rate = Rate::Sync(Division::new(8, crate::motion::division::Feel::Triplet).unwrap());
    let mut clock = at(0.);
    clock.voice_start = 40;
    clock.seed = Seed {
        note_tick: 1234,
        key: 60,
    };
    let read = |clock: &Clock, p: &LfoParams| -> Vec<f32> {
        (0..16)
            .map(|i| {
                let mut c = *clock;
                c.tick = 1234. + f64::from(i) * 320. + 37.;
                Lfo::value(c, p)
            })
            .collect()
    };
    let first = read(&clock, &p);
    let _ = Lfo::value(
        Clock {
            tick: 9999.,
            ..clock
        },
        &p,
    );
    assert_eq!(first, read(&clock, &p));
    let mut other = clock;
    other.seed.note_tick = 1235;
    assert_ne!(first, read(&other, &p));
}

#[test]
fn v4_shapes_free_rate_fine_phase_and_origins() {
    let sine = base_params(Shape::Sine);
    assert_eq!(Lfo::value(at(0.), &sine), 0.);
    assert!((Lfo::value(at(960.), &sine) - 1.).abs() < 1e-6);
    assert!((Lfo::value(at(2880.), &sine) + 1.).abs() < 1e-6);
    let tri = base_params(Shape::Triangle);
    assert_eq!(Lfo::value(at(0.), &tri), -1.);
    assert_eq!(Lfo::value(at(1920.), &tri), 1.);
    let up = base_params(Shape::SawUp);
    assert_eq!(Lfo::value(at(0.), &up), -1.);
    assert!((Lfo::value(at(3839.999), &up) - 1.).abs() < 1e-4);
    let down = base_params(Shape::SawDown);
    assert_eq!(Lfo::value(at(0.), &down), 1.);

    let mut p = base_params(Shape::Sine);
    p.rate = Rate::FreeHz(1.0);
    let mut c = at(0.);
    c.bpm = 120.;
    assert!((Lfo::value(Clock { tick: 480., ..c }, &p) - 1.).abs() < 1e-6);
    p.fine = 2.0;
    assert!((Lfo::value(Clock { tick: 240., ..c }, &p) - 1.).abs() < 1e-6);
    p.fine = 1.0;
    p.phase_deg = 90.0;
    assert!((Lfo::value(c, &p) - 1.).abs() < 1e-6);
    p.phase_deg = 0.0;
    p.origin = Origin::Note;
    c.seed.note_tick = 100;
    assert!(Lfo::value(Clock { tick: 100., ..c }, &p).abs() < 1e-6);
    assert!((Lfo::value(Clock { tick: 580., ..c }, &p) - 1.).abs() < 1e-6);
    p.origin = Origin::Free;
    c.voice_start = 200;
    assert!(Lfo::value(Clock { tick: 200., ..c }, &p).abs() < 1e-6);
    assert!((Lfo::value(Clock { tick: 680., ..c }, &p) - 1.).abs() < 1e-6);
}

#[test]
fn v4_delay_and_fade_in_bars_and_polarity() {
    let mut p = base_params(Shape::Square);
    p.delay_bars = 1.0;
    p.fade_bars = 1.0;
    for (tick, expected) in [
        (0., 0.),
        (3839., 0.),
        (3840., 0.),
        (5760., -0.5),
        (7680., 1.),
    ] {
        let v = Lfo::value(at(tick), &p);
        assert!((v - expected).abs() < 1e-6, "tick {tick}: {v}");
    }
    p.bipolar = false;
    p.delay_bars = 1.0;
    p.fade_bars = 0.0;
    assert_eq!(Lfo::value(at(0.), &p), 0.);
    assert_eq!(Lfo::value(at(3839.), &p), 0.);
    assert_eq!(Lfo::value(at(3840.), &p), 1.);
    assert_eq!(Lfo::value(at(5760.), &p), 0.);
}

#[test]
fn v4_steps_table_glide_and_grid_edges() {
    let mut p = base_params(Shape::Steps);
    p.steps[0] = (-1., 1.);
    p.steps[1] = (1., 0.5);
    assert_eq!(Lfo::value(at(0.), &p), -1.);
    assert!((Lfo::value(at(960.), &p)).abs() < 1e-6);
    assert_eq!(Lfo::value(at(1920.), &p), 1.);
    assert_eq!(Lfo::value(at(2880.), &p), 1.);

    let mut gated = base_params(Shape::Steps);
    gated.rate = Rate::Sync(Division::new(4, crate::motion::division::Feel::Straight).unwrap());
    gated.count = 3;
    gated.steps[0] = (-1., 0.);
    gated.steps[1] = (1., 0.);
    gated.steps[2] = (0., 0.);
    let mut c = at(0.);
    c.frame = Some(Frame {
        absolute: 6857,
        sample_rate: 48000,
    });
    c.tick = 6857. * 140. * 960. / (60. * 48000.); // inverse tick below 320
    assert_eq!(Lfo::value(c, &gated), 1.);

    for count in [0, 1, 32, 255] {
        gated.count = count;
        assert!(Lfo::value(at(123.4), &gated).is_finite());
    }
    gated.count = 2;
    gated.steps[1] = (f32::NAN, f32::INFINITY);
    assert!(Lfo::value(at(2000.), &gated).is_finite());
}

#[test]
fn v4_smooth_random_repeatable_and_continuous() {
    let mut p = base_params(Shape::SmoothRandom);
    p.origin = Origin::Note;
    let mut c = at(0.);
    c.seed = Seed {
        note_tick: 480,
        key: 64,
    };
    let mut seq = Vec::new();
    for i in 0..8 {
        let mut q = c;
        q.tick = 480. + f64::from(i) * 480. + 240.;
        seq.push(Lfo::value(q, &p));
    }
    for (i, first) in seq.iter().enumerate() {
        let mut q = c;
        q.tick = 480. + i as f64 * 480. + 240.;
        assert_eq!(Lfo::value(q, &p), *first);
        assert!(first.abs() <= 1.);
    }
    let mut near = c;
    near.tick = 480. + 3839.9;
    let mut after = c;
    after.tick = 480. + 3840.1;
    let v1 = Lfo::value(near, &p);
    let v2 = Lfo::value(after, &p);
    assert!((v1 - v2).abs() < 0.01, "{v1} vs {v2}");
}

#[test]
fn v4_pattern_cycle_addresses_random_and_hold_repeats() {
    let mut p = base_params(Shape::Hold);
    p.origin = Origin::Note;
    let mut c = at(1920.);
    c.pattern = Some(PatternPhase {
        cycle: 3,
        fraction: 0.8,
    });
    let a = Lfo::value(c, &p);
    let _ = Lfo::value(
        Clock {
            pattern: Some(PatternPhase {
                cycle: 4,
                fraction: 0.8,
            }),
            ..c
        },
        &p,
    );
    assert_eq!(Lfo::value(c, &p), a);
    let b = Lfo::value(
        Clock {
            pattern: Some(PatternPhase {
                cycle: 4,
                fraction: 0.8,
            }),
            ..c
        },
        &p,
    );
    assert_ne!(a, b);
    // Pattern phase already includes rate, fine and offset.
    p.rate = Rate::FreeHz(13.0);
    p.fine = 1.7;
    p.phase_deg = 123.0;
    assert_eq!(Lfo::value(c, &p), a);
}

#[test]
fn v4_finite_guard_no_alloc_and_block_size_invariance() {
    for shape in [
        Shape::Sine,
        Shape::Triangle,
        Shape::SawUp,
        Shape::SawDown,
        Shape::Square,
        Shape::Pulse,
        Shape::Hold,
        Shape::SmoothRandom,
        Shape::Steps,
    ] {
        check_guard_and_blocks(shape);
    }
}

#[cfg(test)]
fn check_guard_and_blocks(shape: Shape) {
    let mut p = triplet_square();
    p.shape = shape;
    p.steps[0] = (-1., 0.5);
    p.steps[1] = (1., 0.);
    let mut c = at(0.);
    c.bpm = 140.;
    let mut samples = [0f32; 4096];
    crate::alloc_guard::assert_no_alloc(|| {
        for (frame, slot) in samples.iter_mut().enumerate() {
            let mut q = c;
            q.tick = frame as f64 * 140. * 960. / (60. * 48000.);
            q.frame = Some(Frame {
                absolute: frame as i64,
                sample_rate: 48000,
            });
            *slot = Lfo::value(q, &p);
            assert!(slot.is_finite() && slot.abs() <= 1.);
        }
        for (tick, bpm) in [
            (f64::NAN, 120.),
            (f64::INFINITY, 120.),
            (1e30, 120.),
            (0., f64::NAN),
            (0., -5.),
        ] {
            let q = Clock {
                tick,
                frame: Some(Frame {
                    absolute: i64::MAX,
                    sample_rate: 0,
                }),
                pattern: Some(PatternPhase {
                    cycle: i64::MAX,
                    fraction: f64::NAN,
                }),
                bpm,
                voice_start: i64::MIN,
                seed: Seed {
                    note_tick: i64::MAX,
                    key: 255,
                },
            };
            assert!(Lfo::value(q, &p).is_finite());
        }
    });
    let mut rendered = [0f32; 4096];
    for block in [64usize, 256, 480, 512, 4096] {
        let mut start = 0;
        while start < 4096 {
            let end = (start + block).min(4096);
            for (frame, slot) in rendered.iter_mut().enumerate().take(end).skip(start) {
                let mut q = c;
                q.tick = frame as f64 * 140. * 960. / (60. * 48000.);
                q.frame = Some(Frame {
                    absolute: frame as i64,
                    sample_rate: 48000,
                });
                *slot = Lfo::value(q, &p);
            }
            start = end;
        }
        assert_eq!(samples, rendered, "block {block}");
    }
    p.fine = f64::NAN;
    p.phase_deg = f64::INFINITY;
    p.delay_bars = f64::NAN;
    p.fade_bars = -f64::INFINITY;
    p.width = f32::NAN;
    p.rate = Rate::FreeHz(f64::NAN);
    assert!(Lfo::value(c, &p).is_finite());
}

#[test]
fn v4_signed_note_ties_follow_core() {
    use rizz_core::time::{ConstantTempoMap, TempoBpm, Ticks, TimeMap};
    let mut p = triplet_square();
    p.origin = Origin::Note;
    for (sample_rate, bpm, tick, expected) in [(44100, 120., -16, -368), (48000, 96., 2, 63)] {
        let map = ConstantTempoMap::new(TempoBpm::new(bpm).unwrap(), sample_rate).unwrap();
        let edge = map.ticks_to_samples(Ticks(tick)).0;
        assert_eq!(edge, expected);
        for (absolute, want) in [(edge - 1, 0.), (edge, 1.), (edge + 1, 1.)] {
            let clock = Clock {
                bpm,
                frame: Some(Frame {
                    absolute,
                    sample_rate,
                }),
                seed: Seed {
                    note_tick: tick,
                    key: 60,
                },
                ..at(absolute as f64 * bpm * 16. / f64::from(sample_rate))
            };
            assert_eq!(Lfo::value(clock, &p), want);
        }
    }
}

#[test]
fn v4_fractional_step_ties_follow_core() {
    use crate::motion::division::Feel;
    use rizz_core::time::{ConstantTempoMap, TempoBpm, Ticks, TimeMap};

    for (feel, count, index, bpm, edge) in [
        (Feel::Triplet, 24, 1, 140.0_f64, 263),
        (Feel::Dotted, 28, 13, 150., 6143),
    ] {
        let division = Division::new(8, feel).unwrap();
        let mut p = base_params(Shape::Steps);
        p.rate = Rate::Sync(division);
        p.count = count;
        p.steps[index - 1].0 = -1.;
        p.steps[index].0 = 1.;
        // Scale ticks and sample rate inversely to give core an integer tick.
        let scale = i64::from(count) / 2;
        for tempo in [bpm, bpm.next_up(), bpm.next_down()] {
            let map =
                ConstantTempoMap::new(TempoBpm::new(tempo).unwrap(), 44100 / scale as u32).unwrap();
            let first = map
                .ticks_to_samples(Ticks(index as i64 * division.ticks() / 2))
                .0;
            assert_eq!(first, if tempo > bpm { edge - 1 } else { edge });
            crate::alloc_guard::assert_no_alloc(|| {
                for (absolute, expected) in [(first - 1, -1.), (first, 1.), (first + 1, 1.)] {
                    let clock = Clock {
                        bpm: tempo,
                        frame: Some(Frame {
                            absolute,
                            sample_rate: 44100,
                        }),
                        ..at(absolute as f64 * tempo * 16. / 44100.)
                    };
                    assert_eq!(Lfo::value(clock, &p), expected, "{tempo} frame {absolute}");
                }
            });
        }
    }
}

#[test]
fn v4_step_edges_preserve_selected_integer_step() {
    use crate::motion::division::Feel;
    let mut p = base_params(Shape::Steps);
    p.rate = Rate::Sync(Division::new(4, Feel::Straight).unwrap());
    p.count = 3;
    p.steps[0] = (-1., 0.);
    p.steps[1] = (1., 0.);
    p.steps[2] = (0., 0.);
    let expected = [-1., 1., 0.];
    for bpm in [140., 150.] {
        for cycle in [0, 1, 2, 5, 13] {
            for step in 0..3 {
                let tick = cycle as f64 * 960. + step as f64 * 320.;
                let mut exact = at(tick);
                exact.bpm = bpm;
                assert_eq!(
                    Lfo::value(exact, &p),
                    expected[step],
                    "exact bpm {bpm} cycle {cycle} step {step}"
                );
                let edge = (tick * 3000. / bpm).round() as i64;
                for (delta, want) in [
                    (-1, expected[(step + 2) % 3]),
                    (0, expected[step]),
                    (1, expected[step]),
                ] {
                    let frame = edge + delta;
                    let clock = Clock {
                        tick: frame as f64 * bpm / 3000.,
                        frame: Some(Frame {
                            absolute: frame,
                            sample_rate: 48000,
                        }),
                        pattern: None,
                        bpm,
                        voice_start: 0,
                        seed: Seed {
                            note_tick: 0,
                            key: 60,
                        },
                    };
                    assert_eq!(
                        Lfo::value(clock, &p),
                        want,
                        "frame bpm {bpm} cycle {cycle} step {step} delta {delta}"
                    );
                }
            }
        }
    }
    // Exact rational boundary 4/3 at 150 BPM without frame snapping.
    let mut exact = at(1280.);
    exact.bpm = 150.;
    assert_eq!(Lfo::value(exact, &p), 1.);
}

#[test]
fn v4_note_onset_gate_uses_rounded_absolute_frame() {
    let mut p = triplet_square();
    p.origin = Origin::Note;
    let mut edge = at(6857. * 140. / 3000.);
    edge.frame = Some(Frame {
        absolute: 6857,
        sample_rate: 48000,
    });
    edge.seed = Seed {
        note_tick: 320,
        key: 60,
    };
    assert_eq!(Lfo::value(edge, &p), 1.);
    let mut before = edge;
    before.tick = 6856. * 140. / 3000.;
    before.frame = Some(Frame {
        absolute: 6856,
        sample_rate: 48000,
    });
    assert_eq!(Lfo::value(before, &p), 0.);

    // A zero-fade delay edge rounded down also opens on its rounded frame.
    p.delay_bars = 0.2; // 768 ticks after note onset 320 -> edge 1088.
    let edge_frame = (1088.0_f64 * 3000.0 / 140.0).round() as i64;
    assert_eq!(edge_frame, 23314);
    let mut delayed = edge;
    delayed.tick = edge_frame as f64 * 140. / 3000.;
    delayed.frame = Some(Frame {
        absolute: edge_frame,
        sample_rate: 48000,
    });
    assert_eq!(Lfo::value(delayed, &p), 1.);
    let mut before_delay = delayed;
    before_delay.tick = (edge_frame - 1) as f64 * 140. / 3000.;
    before_delay.frame = Some(Frame {
        absolute: edge_frame - 1,
        sample_rate: 48000,
    });
    assert_eq!(Lfo::value(before_delay, &p), 0.);

    // Fade still uses fractional tick time after the gate opens.
    let mut fade = triplet_square();
    fade.origin = Origin::Note;
    fade.fade_bars = 1.0;
    assert_eq!(Lfo::value(edge, &fade), 0.);
    let mut half = edge;
    half.tick = 2240.;
    half.frame = Some(Frame {
        absolute: 48000,
        sample_rate: 48000,
    });
    assert!((Lfo::value(half, &fade) - 0.5).abs() < 1e-6);
}
