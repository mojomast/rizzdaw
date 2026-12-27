//! Static target response of the built-in eight-band Equalizer. The workspace
//! schedules this on its worker; the rack caches by settings and sample rate.
//! No audio callbacks, spectrum estimates, or parameter writes.

#[cfg(any(feature = "workspace-experimental", test))]
use rizz_core::{BuiltinKind, DeviceKind, DeviceSlot};
use rizz_dsp::equalizer;

const INTERVALS: usize = 384;

/// Returns log-spaced `(Hz, dB)` pairs from 20 Hz through the
/// lesser of 20 kHz and Nyquist. A bypassed slot has unity response. Returns
/// `None` for a different device, an empty frequency range or non-finite output.
/// The DSP owns parameter defaults, mode decoding, band bypass and solo mixing.
#[must_use]
#[cfg(any(feature = "workspace-experimental", test))]
pub fn compute(slot: &DeviceSlot, sample_rate: u32) -> Option<Vec<(f32, f32)>> {
    if !matches!(slot.kind(), DeviceKind::Builtin(BuiltinKind::Equalizer)) {
        return None;
    }
    let bands = equalizer::bands(|_, desc| slot.params().get(desc.key));
    sample(&bands, slot.enabled(), sample_rate)
}

pub(crate) fn sample(
    bands: &[equalizer::Band; equalizer::BANDS],
    enabled: bool,
    sample_rate: u32,
) -> Option<Vec<(f32, f32)>> {
    let top = (f64::from(sample_rate) * 0.5).min(20_000.0);
    if top <= 20.0 {
        return None;
    }
    let response = enabled.then(|| equalizer::Response::new(bands, sample_rate));
    let mut grid = Vec::with_capacity(INTERVALS + 1 + bands.len());
    for i in 0..=INTERVALS {
        let t = i as f64 / INTERVALS as f64;
        grid.push((20.0 * (top / 20.0).powf(t)) as f32);
    }
    // A narrow notch can disappear between bins. Include exact centres,
    // respecting the processor's pre-warp limit at low render rates.
    for b in bands.iter().filter(|b| b.enabled) {
        let hz = b.hz.min(sample_rate as f32 * 0.49);
        if (20.0..=top as f32).contains(&hz) {
            grid.push(hz);
        }
    }
    grid.sort_unstable_by(f32::total_cmp);
    grid.dedup();
    grid.into_iter()
        .map(|hz| {
            let db = response.as_ref().map_or(0.0, |eq| eq.magnitude_db(hz));
            db.is_finite().then_some((hz, db))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{DeviceId, ParamValues};

    fn eq() -> DeviceSlot {
        DeviceSlot::new(DeviceId::new(), DeviceKind::Builtin(BuiltinKind::Equalizer))
    }

    #[test]
    fn neutral_curve_spans_three_decades_or_stops_at_nyquist() {
        let points = compute(&eq(), 48_000).unwrap();
        assert!(points.len() >= 385);
        assert_eq!(points[0].0, 20.0);
        assert!(points.iter().any(|p| p.0 == 200.0));
        assert!(points.iter().any(|p| p.0 == 2_000.0));
        assert_eq!(points.last().unwrap().0, 20_000.0);
        assert!(points.iter().all(|&(_, db)| db.abs() < 1e-5));

        let low_rate = compute(&eq(), 22_050).unwrap();
        assert_eq!(low_rate.last().unwrap().0, 11_025.0);
        assert!(low_rate.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn coincident_bells_add_in_db_and_high_q_nulls_survive_between_bins() {
        let params = ParamValues::new()
            .with("band4_freq_hz", 1379.)
            .with("band4_gain_db", 9.)
            .with("band5_freq_hz", 1379.)
            .with("band5_gain_db", -3.)
            .with("band5_q", 18.);
        let centre = |params| {
            let curve = compute(&eq().with_params(params), 48_000).unwrap();
            assert!(curve.windows(2).all(|p| p[0].0 < p[1].0));
            curve.iter().find(|p| p.0 == 1379.).unwrap().1
        };
        assert!((centre(params.clone()) - 6.).abs() < 0.01);
        assert!((centre(params.clone().with("band4_enabled", 0.)) + 3.).abs() < 0.01);
        assert!(centre(params.with("band5_mode", 3.)) < -100.);
    }

    #[test]
    fn bell_peak_and_slot_bypass() {
        let slot = eq().with_params(
            ParamValues::new()
                .with("band5_freq_hz", 2_000.0)
                .with("band5_gain_db", 6.0),
        );
        let points = compute(&slot, 48_000).unwrap();
        let peak = points.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert_eq!(peak.0, 2_000.0);
        assert!((peak.1 - 6.0).abs() < 0.01);
        let bypass = compute(&slot.with_enabled(false), 48_000).unwrap();
        assert!(bypass.iter().all(|&(_, db)| db == 0.0));
    }

    #[test]
    fn last_band_solo_auditions_its_region_unless_disabled() {
        let params = ParamValues::new().with("band8_solo", 1.0);
        let solo = compute(&eq().with_params(params.clone()), 48_000).unwrap();
        assert!(solo[0].1 < -40.0);
        let disabled = eq().with_params(params.with("band8_enabled", 0.0));
        assert!(compute(&disabled, 48_000).unwrap()[0].1.abs() < 1e-5);
    }

    #[test]
    fn unavailable_curves_are_distinct_from_unity() {
        assert!(compute(&eq(), 0).is_none());
        assert!(compute(&eq(), 40).is_none());
        let filter = eq().with_kind(DeviceKind::Builtin(BuiltinKind::Filter));
        assert!(compute(&filter, 48_000).is_none());
    }
}
