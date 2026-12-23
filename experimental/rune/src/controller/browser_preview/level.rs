//! One static, stereo-linked audition trim. Gated RMS is a loudness proxy,
//! not integrated LUFS; the ceiling is a sample peak, not a true peak.

const TARGET: f64 = 0.125_892_54; // -18 dBFS RMS
const FLOOR_POWER: f64 = 0.000_01; // -50 dBFS
const MAX_BOOST: f64 = 1.995_262_31; // +6 dB
const CEILING: f64 = 0.891_250_93; // -1 dBFS

pub(crate) fn preview_gain(volume: f32, normalize: bool, trim: f32) -> f32 {
    if !volume.is_finite() {
        return 0.0;
    }
    volume.clamp(0.0, 1.0) * if normalize { trim } else { 1.0 }
}

/// Scan only the bounded playback copy. Gate 50 ms windows so a long silent
/// tail cannot inflate gain. Check *every* sample for peaks, even in gated
/// windows. An empty right plane denotes mono, as in the playback cursor.
pub(crate) fn analyze(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    mut cancelled: impl FnMut() -> bool,
) -> Option<f32> {
    // Limit cancellation latency even for invalid rate metadata.
    let window = (sample_rate / 20).clamp(1, 38_400) as usize;
    let mut energy = 0.0;
    let mut active = 0;
    let mut peak = 0.0_f64;
    let right = if right.is_empty() { left } else { right };
    for (l, r) in left.chunks(window).zip(right.chunks(window)) {
        if cancelled() {
            return None;
        }
        let mut sum = 0.0;
        for &sample in l.iter().chain(r) {
            if sample.is_finite() {
                let x = f64::from(sample);
                peak = peak.max(x.abs());
                sum += x * x;
            }
        }
        let count = l.len() + r.len();
        if sum > FLOOR_POWER * count as f64 {
            energy += sum;
            active += count;
        }
    }
    if cancelled() {
        return None;
    }
    let trim = if active == 0 {
        1.0
    } else {
        (TARGET / (energy / active as f64).sqrt()).min(MAX_BOOST)
    };
    Some(if peak > 0.0 {
        trim.min(CEILING / peak)
    } else {
        trim
    } as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trim(l: &[f32], r: &[f32]) -> f32 {
        analyze(l, r, 48_000, || false).unwrap()
    }

    fn close(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
    }

    #[test]
    fn empty_silent_nonfinite_and_low_noise_are_not_boosted() {
        assert_eq!(trim(&[], &[]), 1.0);
        assert_eq!(trim(&[0.0; 4800], &[]), 1.0);
        assert_eq!(
            trim(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY], &[]),
            1.0
        );
        let noise: Vec<_> = (0..8000)
            .map(|i| ((i * 71 % 101) as f32 - 50.0) * 0.00006)
            .collect();
        assert_eq!(trim(&noise, &[]), 1.0);
    }

    #[test]
    fn quiet_boost_stops_at_six_db_and_loud_audio_reaches_target() {
        close(trim(&[0.01; 2400], &[]), 1.995_262_3);
        close(trim(&[0.1; 50], &[]) * 0.1, 0.125_892_54);
        close(trim(&[4.0; 50], &[]) * 4.0, 0.125_892_54);
        close(trim(&[f32::MAX], &[]) * f32::MAX, 0.125_892_54);
    }

    #[test]
    fn user_volume_scales_the_trim_and_bypass_ignores_it() {
        let boost = trim(&[0.01; 128], &[]);
        close(preview_gain(0.75, true, boost), 1.496_446_7);
        assert_eq!(preview_gain(0.75, false, boost), 0.75);
        assert_eq!(preview_gain(2.0, true, boost), boost);
        assert_eq!(preview_gain(0.0, true, boost), 0.0);
        assert_eq!(preview_gain(f32::NAN, true, boost), 0.0);
    }

    #[test]
    fn stereo_uses_both_powers_without_phase_cancellation() {
        close(trim(&[0.4; 400], &[-0.4; 400]), 0.314_731_36);
        // Mean power = (0.14² + 0.02²) / 2 = 0.01.
        close(trim(&[0.14; 400], &[-0.02; 400]), 1.258_925_4);
    }

    #[test]
    fn transient_on_either_side_caps_the_whole_preview() {
        let mut hit = [0.0; 2400];
        hit[2399] = -1.25;
        let bed = [0.01; 2400];
        close(trim(&bed, &hit) * 1.25, 0.891_250_9);
        close(trim(&hit, &bed) * 1.25, 0.891_250_9);
    }

    #[test]
    fn long_preview_ignores_silent_tail_but_catches_last_peak_and_cancels() {
        let mut samples = vec![0.0; 1_411_200];
        samples[..2400].fill(0.1);
        close(trim(&samples, &[]), 1.258_925_4);
        samples[1_411_199] = 1.0;
        close(trim(&samples, &[]), 0.891_250_9);
        let mut polls = 0;
        assert!(
            analyze(&samples, &[], 48_000, || {
                polls += 1;
                polls == 3
            })
            .is_none()
        );
        assert_eq!(polls, 3);
    }
}
