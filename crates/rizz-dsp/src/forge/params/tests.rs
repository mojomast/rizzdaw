use super::*;

#[test]
fn scalar_ids_and_tapers_are_total_and_unambiguous() {
    for (i, d) in V1.descriptors().iter().enumerate() {
        assert_eq!(V1.resolve(d.key), Some(ParamId(i as u16)));
        assert!(!d.help.is_empty());
        assert!((d.min..=d.max).contains(&d.default));
        match d.taper {
            Taper::Linear | Taper::Log => {
                assert_eq!(d.smoothing_ms, 5.);
                for n in [0., 0.125, 0.5, 0.875, 1.] {
                    let physical = d.denormalize(n).unwrap();
                    assert!(
                        (d.normalize(physical).unwrap() - n).abs() < 1e-12,
                        "{}",
                        d.key
                    );
                }
                assert!(d.denormalize(f64::NAN).is_none());
                assert!(d.normalize(f64::INFINITY).is_none());
            }
            Taper::Choice(names) => {
                assert_eq!(names.len(), d.max as usize + 1);
                assert_eq!(d.smoothing_ms, 0.);
                assert!(d.denormalize(0.5).is_none());
            }
            Taper::Integer => assert_eq!(d.default.fract(), 0.),
        }
    }
    for name in RATE_PATTERNS.into_iter().chain([
        "osc01.pos",
        "fm.index",
        "ring",
        "noise.level",
        "fx.1.mix",
        "macro9",
        "lfo4.step.33.value",
    ]) {
        assert!(V1.resolve(name).is_none());
    }
}

#[test]
fn decimal_envelope_minimums_normalize_to_the_wire_minimum() {
    for key in ["env1.decay", "env1.release", "env3.decay"] {
        let d = V1::get(key).unwrap();
        assert_eq!(d.normalize(0.001), Some(0.), "{key}");
    }
}

#[test]
fn physical_units_and_discrete_defaults() {
    let cutoff = V1::get("filter1.cutoff").unwrap();
    assert_eq!((cutoff.unit, cutoff.default), ("Hz", 1000.));
    assert!((cutoff.denormalize(1. / 3.).unwrap() - 200.).abs() < 1e-9);
    assert_eq!(V1::get("osc2.curve").unwrap().denormalize(0.5), Some(1.));
    assert_eq!(
        V1::get("env3.release_curve").unwrap().normalize(-50.),
        Some(0.25)
    );
    for (key, expected) in [
        ("filter1.mode", "low"),
        ("filter2.mode", "off"),
        ("osc2.table", "Basic"),
        ("lfo3.sync", "1/4"),
        ("lfo4.bipolar", "true"),
        ("lfo4.global", "false"),
    ] {
        let d = V1::get(key).unwrap();
        let Taper::Choice(names) = d.taper else {
            panic!("{key}")
        };
        assert_eq!(names[d.default as usize], expected);
    }
}
