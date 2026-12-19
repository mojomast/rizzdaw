use super::*;

#[test]
fn factory_pattern_removal_survives_reexpansion() {
    let mut draft = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let pattern = json!({"steps":[{"length":"1/2","rate":"1/4"}]});
    let preset = Preset {
        name: "Bass · Orbit".into(),
        patch: json!({"version":1,"preset":"Orbit","set":{"lfo1.pattern":pattern,"lfo2.pattern":pattern,"lfo1.sync":"1/8"}}),
        mappings: vec![],
    };
    for rate in ["1/4", "1/8", "1/8T", "1/16"] {
        draft.select(&preset).unwrap();
        assert!(draft.wobble_rate("1/32").is_err());
        assert_eq!(draft.patch(), &preset.patch);
        draft.wobble_rate(rate).unwrap();
        let req = draft.request().unwrap();
        assert!(req.replace);
        assert_eq!(req.body["preset"], "Orbit");
        assert_eq!(req.body["set"]["lfo1.sync"], rate);
        assert_eq!(req.body["set"].get("lfo1.pattern"), Some(&Value::Null));
        assert_eq!(req.body["set"]["lfo2.pattern"], pattern);
        assert_eq!(req.grit, None);
    }
    draft.select(&preset).unwrap();
    draft.pattern("lfo2.pattern", None).unwrap();
    let body = draft.request().unwrap().body;
    assert_eq!(body["set"].get("lfo2.pattern"), Some(&Value::Null));
    assert_eq!(body["set"]["lfo1.pattern"], pattern);
}

#[test]
fn preset_query_matches_factory_metadata_tokens() {
    let factory = rizz_dsp::forge::presets::find("Deep Diction").unwrap();
    let preset = Preset::from_factory(factory).unwrap();
    assert_eq!(preset.patch["preset"], factory.name);
    assert_eq!(
        preset
            .mappings
            .iter()
            .map(|m| m.key.as_str())
            .collect::<Vec<_>>(),
        ["lfo1.sync", "matrix.1.depth", "filter1.drive", "osc1.pos"]
    );
    assert!(preset.matches_query(""));
    assert!(preset.matches_query("deep"));
    assert!(preset.matches_query("dubstep vowel"));
    assert!(preset.matches_query("WOBBLE"));
    assert!(preset.matches_query("bank:wobble"));
    assert!(preset.matches_query("GENRE:DUBSTEP"));
    assert!(preset.matches_query("genre:dubstep"));
    assert!(preset.matches_query("character:vowel"));
    assert!(preset.matches_query("key:f#"));
    assert!(preset.matches_query("key:F♯m"));
    assert!(preset.matches_query("key:f#2"));
    assert!(preset.matches_query("key:F♯2"));
    assert!(preset.matches_query("key:G♭2"));
    assert!(preset.matches_query("deep genre:dubstep key:f#2"));
    assert!(preset.matches_query("character:\"vowel\""));
    assert!(!preset.matches_query("key:f#3"));
    assert!(!preset.matches_query("key:G♭3"));
    assert!(!preset.matches_query("key:f#m2"));
    assert!(!preset.matches_query("key:coffee"));
    assert!(!preset.matches_query("genre:ambient"));
    assert!(!preset.matches_query("character:airy"));
    assert!(!preset.matches_query("bank:pad"));
    assert!(!preset.matches_query("neuro"));

    let custom = Preset {
        name: "User Custom".into(),
        patch: json!({"version":1,"set":{},"route":[]}),
        mappings: Vec::new(),
    };
    assert!(!custom.matches_query("genre:dubstep"));
    assert!(!custom.matches_query("key:f#2"));
    assert!(custom.matches_query("custom"));
}

#[test]
fn quoted_scoped_preset_query_requires_the_exact_factory_metadata_value() {
    let preset =
        |name| Preset::from_factory(rizz_dsp::forge::presets::find(name).unwrap()).unwrap();
    let parade = preset("Parade Float");
    let wobble = preset("Wobble 1/8T");
    assert!(parade.matches_query("character:\"wide\""));
    assert!(!wobble.matches_query("character:\"wide\""));
    assert!(wobble.matches_query("character:wide"));
    assert!(wobble.matches_query("character:\"wide sweep\""));
    assert!(!parade.matches_query("character:\"wide sweep\""));
}

#[test]
fn performance_ranges_are_distinct_from_registry_and_grit_is_explicit() {
    let map = |label: &str, key: &str| Mapping {
        label: label.into(),
        key: key.into(),
    };
    let grit = map("Grit", "filter1.drive");
    let depth = map("Wobble Depth", "matrix.1.depth");
    let vowel = map("Vowel/Table", "osc1.pos");
    let patch = json!({"version":1,"preset":"Orbit","set":{"filter1.drive":0.75},"route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.4}]});
    let mut d = Draft::new(target(), patch.clone()).unwrap();
    assert!(d.request().is_none());
    d.set_plain("filter1.drive", 36.).unwrap();
    d.set_plain("matrix.1.depth", -1.).unwrap();
    assert_eq!(d.request().unwrap().grit, None);
    for (m, max) in [(&grit, 18.), (&depth, 0.5), (&vowel, 1.)] {
        assert!(d.performance(m, max + 0.01).is_err());
        assert!(d.performance(m, -0.01).is_err());
    }
    assert_eq!(d.request().unwrap().grit, None);
    d.performance(&depth, 0.5).unwrap();
    d.performance(&vowel, 0.875).unwrap();
    let req = d.request().unwrap();
    assert_eq!(req.body["set"]["matrix.1.depth"], 0.75);
    assert_eq!(req.last_touched, Some("osc1.pos"));
    assert_eq!(req.body["set"]["osc1.pos"], 0.875);
    assert_eq!(req.grit, None);
    assert!(req.body.get("preset").is_none());
    for (db, normalized) in [(0., 0.), (9., 0.5), (18., 1.)] {
        d.performance(&grit, db).unwrap();
        d.set_plain("macro1", 0.125).unwrap();
        let req = d.request().unwrap();
        assert_eq!(req.grit, Some(normalized));
        assert_eq!(req.body["set"]["filter1.drive"], normalized / 2.);
    }
    d.select(&Preset {
        name: "Orbit".into(),
        patch,
        mappings: vec![],
    })
    .unwrap();
    assert_eq!(d.request().unwrap().grit, None);
    d.performance(&grit, 9.).unwrap();
    d.cancel();
    assert!(d.request().is_none());
}

#[test]
fn filter_drive_can_recover_without_discarding_the_draft() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{"filter1.drive":0.25}})).unwrap();
    let grit = Mapping {
        label: "Grit".into(),
        key: "filter1.drive".into(),
    };
    d.performance(&grit, 9.).unwrap();
    assert_eq!(d.request().unwrap().grit, Some(0.5));
    d.unlink_shaper();
    assert!(d.request().is_none());

    d.performance(&grit, 18.).unwrap();
    d.set_plain("filter2.drive", 9.).unwrap();
    assert!(d.set("filter1.drive", json!(-1.)).is_err());
    assert_eq!(d.request().unwrap().grit, Some(1.));
    d.set_plain("filter1.drive", 27.).unwrap();
    let req = d.request().unwrap();
    assert_eq!(req.grit, None);
    assert_eq!(req.body["set"]["filter1.drive"], 0.75);
    assert_eq!(req.body["set"]["filter2.drive"], 0.25);
    d.performance(&grit, 0.).unwrap();
    assert_eq!(d.request().unwrap().grit, Some(0.));
    d.set("filter1.drive", json!(0.)).unwrap();
    assert_eq!(d.request().unwrap().grit, None);
}

#[test]
fn inherited_pattern_requires_explicit_removal_and_preserves_steps() {
    let steps = json!({"steps":[{"length":"1/2","rate":"1/8T"},{"length":"1/4","rate":"hold"}]});
    let patch = json!({"version":1,"set":{"lfo1.sync":"1/4","lfo1.pattern":steps,"lfo1.global":true,"lfo1.step.32.value":0.125}});
    let mut d = Draft::new(target(), patch.clone()).unwrap();
    assert!(d.set("lfo1.origin", json!("note")).is_err());
    assert!(d.set("lfo1.sync", json!("free")).is_err());
    assert!(
        d.pattern("lfo1.pattern", Some(json!({"steps":[]})))
            .is_err()
    );
    assert!(!d.dirty());
    d.set("lfo1.shape", json!("steps")).unwrap();
    d.set_plain("lfo1.step.1.value", -0.5).unwrap();
    d.set_plain("env1.attack", 0.5).unwrap();
    let r = d.request().unwrap();
    assert_eq!(r.body["set"]["env1.attack"], 0.05);
    assert_eq!(r.body["set"]["lfo1.pattern"], steps);
    assert_eq!(r.body["set"]["lfo1.step.1.value"], 0.25);
    assert_eq!(r.body["set"]["lfo1.step.32.value"], 0.125);
    d.pattern("lfo1.pattern", None).unwrap();
    d.set("lfo1.sync", json!("free")).unwrap();
    assert_eq!(
        d.request().unwrap().body["set"].get("lfo1.pattern"),
        Some(&Value::Null)
    );
    d.cancel();
    assert_eq!(d.patch(), &patch);
}

#[test]
fn matrix_overrides_are_normalized_but_routes_are_signed() {
    let a = json!({"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":-0.5});
    let b = json!({"slot":8,"source":"macro8","via":"env3","dest":"osc2.pos","depth":0.2});
    let mut d = Draft::new(
        target(),
        json!({"version":1,"set":{"matrix.8.depth":0.125},"route":[a,b]}),
    )
    .unwrap();
    assert_eq!(d.plain("matrix.1.depth"), Some(-0.5));
    assert_eq!(d.plain("matrix.8.depth"), Some(-0.75));
    assert!(d.set_plain("matrix.2.depth", 1.).is_err());
    assert!(d.route(1, Some(b.clone())).is_err());
    d.set_plain("matrix.1.depth", 0.5).unwrap();
    let mut edit = a.clone();
    edit["via"] = json!("velocity");
    d.route(1, Some(edit)).unwrap();
    let r = d.request().unwrap();
    assert_eq!(r.body["set"]["matrix.1.depth"], 0.75);
    assert_eq!(r.body["route"][0]["depth"], -0.5);
    assert_eq!(r.body["route"][1], b);
    d.route(1, None).unwrap();
    let request = d.request().unwrap();
    assert!(request.body["set"].get("matrix.1.depth").is_none());
    assert_eq!(request.body["set"]["matrix.8.depth"], 0.125);
    let mut stale = d.target();
    stale.revision += 1;
    assert_ne!(stale, request.target);
}

#[test]
fn rate_pattern_editor_preserves_canonical_shape_and_bounds() {
    use crate::forge::modulation::RatePatternEdit;

    let mut pattern = RatePatternEdit::starter();
    assert_eq!(pattern.len(), 4);
    assert_eq!(pattern.mode(), "reset");
    assert!(pattern.value().get("mode").is_none());
    assert_eq!(pattern.step(0).unwrap().length, "1/2");
    assert_eq!(pattern.step(0).unwrap().rate, "1/4");
    assert!(RatePatternEdit::from_value(json!({"steps":[]})).is_err());

    pattern.set_continuous(true);
    assert_eq!(pattern.mode(), "continuous");
    pattern.set_continuous(false);
    assert_eq!(pattern.mode(), "reset");
    assert!(pattern.value().get("mode").is_none());

    pattern.cycle_step_length(0, false).unwrap();
    assert_eq!(pattern.step(0).unwrap().length, "1/2D");
    pattern.cycle_step_rate(0, true).unwrap();
    assert_eq!(pattern.step(0).unwrap().rate, "1/2T");
    assert!(pattern.set_step_length(0, "hold").is_err());
    assert!(pattern.set_step_rate(0, "free").is_err());
    pattern.set_step_rate(0, "hold").unwrap();
    assert_eq!(pattern.step(0).unwrap().rate, "hold");

    while pattern.len() < RatePatternEdit::MAX_STEPS {
        pattern.add_step().unwrap();
    }
    assert!(pattern.add_step().is_err());
    assert!(pattern.remove_step(32).is_err());
    assert!(!pattern.remove_step(31).unwrap());
    assert_eq!(pattern.len(), 31);

    let mut d = Draft::new(target(), json!({"version":1,"set":{"lfo1.sync":"1/8"}})).unwrap();
    d.pattern("lfo1.pattern", Some(pattern.value().clone()))
        .unwrap();
    assert_eq!(d.rate_pattern("lfo1.pattern"), Some(pattern.clone()));
    assert!(d.rate_pattern("osc1.pos").is_none());
    let mut empty = pattern;
    while !empty.is_empty() {
        empty.remove_step(0).unwrap();
    }
    assert!(empty.remove_step(0).is_err());
    d.pattern("lfo1.pattern", None).unwrap();
    assert!(d.rate_pattern("lfo1.pattern").is_none());
}

#[test]
fn rate_pattern_phase_toggle_roundtrip_preserves_mode_representation() {
    use crate::forge::modulation::RatePatternEdit;

    let steps = json!([{"length":"1/2","rate":"1/4"}]);
    for initial in [
        json!({"mode":"reset","steps":steps.clone()}),
        json!({"steps":steps}),
    ] {
        let mut pattern = RatePatternEdit::from_value(initial.clone()).unwrap();
        pattern.set_continuous(true);
        pattern.set_continuous(false);
        assert_eq!(pattern.value(), &initial);
    }
}

#[test]
fn matrix_route_helpers_share_canonical_topology_edits() {
    use crate::forge::modulation::RouteField;

    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    assert_eq!(d.first_free_route_slot(), Some(1));
    d.set_route_present(1, true).unwrap();
    assert_eq!(d.routes()[0]["source"], "lfo1");
    assert_eq!(d.routes()[0]["dest"], "filter1.cutoff");
    assert_eq!(d.routes()[0]["depth"], 0.);
    assert_eq!(d.first_free_route_slot(), Some(2));
    assert!(d.set_route_present(1, true).is_err());

    d.cycle_route(1, RouteField::Source, false).unwrap();
    assert_eq!(d.routes()[0]["source"], "lfo2");
    d.cycle_route(1, RouteField::Destination, true).unwrap();
    assert_eq!(d.routes()[0]["dest"], "glide.time");
    d.cycle_route(1, RouteField::Via, false).unwrap();
    assert_eq!(d.routes()[0]["via"], "lfo1");
    d.cycle_route(1, RouteField::Via, true).unwrap();
    assert!(d.routes()[0].get("via").is_none());

    d.set_plain("matrix.1.depth", 0.5).unwrap();
    d.cycle_route(1, RouteField::Source, false).unwrap();
    assert_eq!(d.plain("matrix.1.depth"), Some(0.5));
    d.set_route_present(1, false).unwrap();
    assert!(d.routes().is_empty());
    assert!(d.patch()["set"].get("matrix.1.depth").is_none());
    assert!(d.set_route_present(1, false).is_err());
}

#[test]
fn oscillator_frames_bounds_and_inactive_warp() {
    let mut d = Draft::new(
        target(),
        json!({"version":1,"set":{"osc1.warp.amount":0.375}}),
    )
    .unwrap();
    assert!(d.set("osc1.unison", json!(17)).is_err());
    d.set("osc1.unison", json!(16)).unwrap();
    d.set("osc1.warp.mode", json!("none")).unwrap();
    assert_eq!(d.plain("osc1.warp.amount"), Some(0.375));
    assert!(d.set("osc1.table", json!("Unknown")).is_err());
    d.set_plain("osc2.pos", 0.25).unwrap();
    assert_eq!(d.last_touched(), Some("osc2.pos"));
    let frames = analysis::Frames::build(rizz_dsp::forge::recipes::find("Basic").unwrap());
    let a = frames.samples(0.);
    let b = frames.samples(0.125);
    let mid = frames.samples(0.0625);
    assert_eq!(a.len(), 2048);
    assert_ne!(a, b);
    assert!(
        a.iter()
            .zip(b)
            .zip(mid)
            .all(|((&x, y), m)| (m - (x + y) * 0.5).abs() < 1e-6)
    );
}

#[test]
fn envelope_preview_uses_descriptor_units_and_canonical_curves() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let shape = analysis::EnvelopeShape::read(&d, 1);
    assert!((shape.attack_s - 0.005).abs() < 1e-6);
    assert!((shape.decay_s - 0.2).abs() < 1e-6);
    assert!((shape.sustain - 0.8).abs() < 1e-6);
    assert!((shape.release_s - 0.2).abs() < 1e-6);
    let default = shape.samples(129);
    assert_eq!(default.len(), 129);
    assert!(default.iter().any(|x| (*x - 1.).abs() < 0.01));
    assert!(default.iter().any(|x| (*x - 0.8).abs() < 0.02));
    assert_eq!(default[128], 0.);

    d.set_plain("env1.attack", 2.).unwrap();
    d.set_plain("env1.release", 4.).unwrap();
    let edited = analysis::EnvelopeShape::read(&d, 1).samples(129);
    assert_ne!(edited, default);

    let curved = |curve: f64| {
        let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
        for (key, value) in [
            ("env1.attack", 0.5),
            ("env1.decay", 0.5),
            ("env1.sustain", 0.5),
            ("env1.release", 0.5),
        ] {
            d.set_plain(key, value).unwrap();
        }
        d.set_plain("env1.attack_curve", curve).unwrap();
        analysis::EnvelopeShape::read(&d, 1).samples(129)
    };
    let (log, linear, exp) = (curved(-100.), curved(0.), curved(100.));
    assert!(log[32] > linear[32] && linear[32] > exp[32]);
}

#[test]
fn envelope_preview_preserves_short_attack_peak() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    d.set_plain("env1.attack", 0.005).unwrap();
    d.set_plain("env1.decay", 0.002).unwrap();
    d.set_plain("env1.release", 1.).unwrap();
    let samples = analysis::EnvelopeShape::read(&d, 1).samples(192);
    assert!(
        samples.iter().any(|x| (*x - 1.).abs() < 0.01),
        "peak missing: max={}",
        samples.iter().fold(0f32, |a, b| a.max(*b))
    );
}

#[test]
fn filter_log_units_real_response_and_bypass() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    d.set_plain("filter1.cutoff", 200.).unwrap();
    assert!((d.patch()["set"]["filter1.cutoff"].as_f64().unwrap() - 1. / 3.).abs() < 1e-10);
    d.set_plain("filter1.drive", 18.).unwrap();
    assert_eq!(d.patch()["set"]["filter1.drive"], 0.5);
    assert_eq!(d.last_touched(), Some("filter1.cutoff"));
    assert!(d.set_plain("filter1.resonance", -0.01).is_err());
    let low = analysis::Response::read(&d, 1).curve();
    assert!(low[0] > low[127]);
    d.set("filter1.mode", json!("off")).unwrap();
    assert_eq!(analysis::Response::read(&d, 1).curve(), vec![0.; 128]);
    assert_eq!(d.plain("filter1.drive"), Some(18.));
}
fn target() -> Target {
    Target {
        track: TrackId::new(),
        slot: DeviceId::new(),
        revision: 19,
    }
}
#[test]
fn simple_is_local_and_target_bound() {
    let t = target();
    let v = json!({"version":1,"set":{"osc1.pos":0.232123456789}});
    let mut d = Draft::new(t, v.clone()).unwrap();
    assert!(d.request().is_none());
    d.set_plain("macro8", 0.625).unwrap();
    assert!(d.set_plain("macro1", 1.1).is_err());
    let r = d.request().unwrap();
    assert_eq!(r.target, t);
    assert_eq!(r.body["set"]["macro8"], 0.625);
    assert_eq!(r.body["set"]["osc1.pos"], v["set"]["osc1.pos"]);
    d.select(&Preset {
        name: "Pulse".into(),
        patch: json!({"version":1,"set":{"macro1":0.2}}),
        mappings: vec![Mapping {
            label: "Wobble Rate".into(),
            key: "lfo1.sync".into(),
        }],
    })
    .unwrap();
    let k = d.mappings(&[])[0].key.clone();
    d.set(&k, json!("1/8T")).unwrap();
    let req = d.request().unwrap();
    assert!(req.replace);
    assert_eq!(req.body["set"]["lfo1.sync"], "1/8T");
    assert!(req.body["set"].get("macro8").is_none());
    d.cancel();
    assert_eq!(d.patch(), &v);
    assert!(d.request().is_none());
}

#[test]
fn reject_unknown_or_malformed_controls() {
    for patch in [
        json!({"version":2,"set":{}}),
        json!({"version":1,"set":{"foo":0}}),
        json!({"version":1,"set":{"macro3":1.1}}),
    ] {
        assert!(Draft::new(target(), patch).is_err());
    }
}

#[test]
fn osc1_position_control_uses_canonical_wire_and_plain_values() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let control = control::ScalarControl::bind(&d, "osc1.pos").unwrap();
    assert_eq!(control.key(), "osc1.pos");
    assert_eq!(control.role(), control::Role::Slider);
    assert_eq!(control.normalized(), 0.);
    assert_eq!(control.normalized_step(), 0.01);
    assert_eq!(control.plain(), Some(0.));
    assert_eq!(control.readout(), "0.000");
    assert_eq!(
        control.accessibility_label("Position"),
        "Position · osc1.pos"
    );
    assert_eq!(control.accessibility_help(), "Sweep between table frames.");

    assert!(
        control
            .apply(&mut d, control::Gesture::SetPlain(0.625))
            .unwrap()
    );
    assert_eq!(d.patch()["set"]["osc1.pos"], 0.625);
    assert_eq!(d.last_touched(), Some("osc1.pos"));

    let control = control::ScalarControl::bind(&d, "osc1.pos").unwrap();
    assert_eq!(control.normalized(), 0.625);
    assert!(control.apply(&mut d, control::Gesture::Step(1.)).unwrap());
    let edited = control::ScalarControl::bind(&d, "osc1.pos").unwrap();
    assert!((edited.normalized() - 0.635).abs() < 1e-12);
    assert!((edited.plain().unwrap() - 0.635).abs() < 1e-12);

    assert!(edited.apply(&mut d, control::Gesture::Reset).unwrap());
    let reset = control::ScalarControl::bind(&d, "osc1.pos").unwrap();
    assert_eq!(reset.normalized(), 0.);
    assert!(!reset.apply(&mut d, control::Gesture::Reset).unwrap());
    assert!(
        reset
            .apply(&mut d, control::Gesture::SetPlain(1.01))
            .is_err()
    );
    assert!(
        reset
            .apply(&mut d, control::Gesture::Step(f64::NAN))
            .is_err()
    );
}

#[test]
fn scalar_input_feel_uses_canonical_fine_ratio_and_drag_travel() {
    assert_eq!(control::FINE_STEP_RATIO, 0.1);
    assert_eq!(control::KNOB_DRAG_SPAN_POINTS, 180.);
    assert_eq!(control::knob_position_delta(45., -10., false), Some(0.25));
    assert_eq!(control::knob_position_delta(10., -90., false), Some(0.5));
    let fine = control::knob_position_delta(0., -18., true).unwrap();
    assert!((fine - 0.01).abs() < 1e-12);
    assert_eq!(control::knob_position_delta(f32::NAN, 0., false), None);

    let d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let continuous = control::ScalarControl::bind(&d, "osc1.pos").unwrap();
    let control::Gesture::Step(delta) = continuous.step_gesture(2., true) else {
        panic!("step gesture");
    };
    assert!((delta - 0.2).abs() < 1e-12);
    let discrete = control::ScalarControl::bind(&d, "osc1.unison").unwrap();
    assert_eq!(discrete.step_gesture(2., true), control::Gesture::Step(2.));

    let mut d = d;
    let mut tx = control::ScalarTransaction::begin(&d, "osc1.pos").unwrap();
    assert_eq!(tx.baseline(), &json!(0.));
    assert_eq!(tx.baseline_normalized(), 0.);
    tx.change(&mut d, control::Gesture::SetPosition(0.625))
        .unwrap();
    assert_eq!(tx.baseline_normalized(), 0.);
    assert_eq!(tx.control().normalized(), 0.625);
}

fn wheel_step(
    d: &mut Draft,
    accumulator: &mut control::DiscreteStepAccumulator,
    detents: f64,
) -> control::ScalarGestureEnd {
    let mut tx = control::ScalarTransaction::begin(d, "osc1.unison").unwrap();
    let units = accumulator.push(tx.control(), detents).unwrap();
    if units != 0. {
        let gesture = tx.control().step_gesture(units, false);
        tx.change(d, gesture).unwrap();
    }
    tx.commit(d).unwrap()
}

#[test]
fn continuous_scalar_noop_preserves_integer_bound_representation() {
    for (wire, position) in [(json!(0), 0.), (json!(1), 1.)] {
        let opening = json!({"version":1,"set":{"osc1.pos":wire}});
        let mut d = Draft::new(target(), opening.clone()).unwrap();
        let revision = d.edit_revision();
        let mut tx = control::ScalarTransaction::begin(&d, "osc1.pos").unwrap();
        assert!(
            !tx.change(&mut d, control::Gesture::SetPosition(position))
                .unwrap()
        );
        assert_eq!(
            tx.commit(&mut d).unwrap(),
            control::ScalarGestureEnd::Commit { changed: false }
        );
        assert_eq!(d.patch(), &opening);
        assert_eq!(d.edit_revision(), revision);
    }
}

#[test]
fn discrete_wheel_accumulator_spans_independent_transactions() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{"osc1.unison":4}})).unwrap();
    let mut accumulator = control::DiscreteStepAccumulator::default();
    for _ in 0..3 {
        assert_eq!(
            wheel_step(&mut d, &mut accumulator, 0.25),
            control::ScalarGestureEnd::Commit { changed: false }
        );
        assert_eq!(d.value("osc1.unison"), Some(json!(4)));
    }
    assert_eq!(
        wheel_step(&mut d, &mut accumulator, 0.25),
        control::ScalarGestureEnd::Commit { changed: true }
    );
    assert_eq!(d.value("osc1.unison"), Some(json!(5)));
    assert_eq!(accumulator.pending(), 0.);

    assert_eq!(
        wheel_step(&mut d, &mut accumulator, -1.),
        control::ScalarGestureEnd::Commit { changed: true }
    );
    assert_eq!(d.value("osc1.unison"), Some(json!(4)));
}

#[test]
fn discrete_wheel_accumulator_cancels_opposite_fractions_before_editing() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{"osc1.unison":4}})).unwrap();
    let mut accumulator = control::DiscreteStepAccumulator::default();
    for detents in [0.25, 0.25, -0.5] {
        assert_eq!(
            wheel_step(&mut d, &mut accumulator, detents),
            control::ScalarGestureEnd::Commit { changed: false }
        );
    }
    assert_eq!(d.value("osc1.unison"), Some(json!(4)));
    assert_eq!(accumulator.pending(), 0.);
}

#[test]
fn discrete_wheel_accumulator_discards_debt_at_control_bounds() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{"osc1.unison":16}})).unwrap();
    let mut accumulator = control::DiscreteStepAccumulator::default();
    for _ in 0..4 {
        wheel_step(&mut d, &mut accumulator, 0.25);
    }
    assert_eq!(d.value("osc1.unison"), Some(json!(16)));
    assert_eq!(accumulator.pending(), 0.);
    wheel_step(&mut d, &mut accumulator, -1.);
    assert_eq!(d.value("osc1.unison"), Some(json!(15)));
}

#[test]
fn discrete_wheel_accumulator_drops_outward_fractions_at_bounds() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{"osc1.unison":16}})).unwrap();
    let mut accumulator = control::DiscreteStepAccumulator::default();
    wheel_step(&mut d, &mut accumulator, 0.75);
    assert_eq!(d.value("osc1.unison"), Some(json!(16)));
    assert_eq!(accumulator.pending(), 0.);
    wheel_step(&mut d, &mut accumulator, -1.);
    assert_eq!(d.value("osc1.unison"), Some(json!(15)));
}

#[test]
fn discrete_wheel_accumulator_drops_remainder_after_landing_on_a_bound() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{"osc1.unison":15}})).unwrap();
    let mut accumulator = control::DiscreteStepAccumulator::default();
    wheel_step(&mut d, &mut accumulator, 0.75);
    wheel_step(&mut d, &mut accumulator, 0.5);
    assert_eq!(d.value("osc1.unison"), Some(json!(16)));
    assert_eq!(accumulator.pending(), 0.);
    wheel_step(&mut d, &mut accumulator, -1.);
    assert_eq!(d.value("osc1.unison"), Some(json!(15)));
}

#[test]
fn discrete_wheel_accumulator_rejects_continuous_and_nonfinite_input() {
    let d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let continuous = control::ScalarControl::bind(&d, "osc1.pos").unwrap();
    let discrete = control::ScalarControl::bind(&d, "osc1.unison").unwrap();
    let mut accumulator = control::DiscreteStepAccumulator::default();
    assert!(accumulator.push(&continuous, 0.25).is_err());
    assert!(accumulator.push(&discrete, f64::NAN).is_err());
    assert_eq!(accumulator.pending(), 0.);
}

#[test]
fn physical_to_logical_points_bounds_input_and_quotient() {
    assert_eq!(
        embedding::physical_to_logical_points(150., Some(1.5)),
        Some(100.)
    );
    assert_eq!(
        embedding::physical_to_logical_points(125., Some(1.25)),
        Some(100.)
    );
    assert_eq!(
        embedding::physical_to_logical_points(90., Some(0.)),
        Some(90.)
    );
    assert_eq!(
        embedding::physical_to_logical_points(90., Some(-1.25)),
        Some(90.)
    );
    assert_eq!(
        embedding::physical_to_logical_points(f32::NAN, Some(1.)),
        None
    );
    assert_eq!(
        embedding::physical_to_logical_points(f32::INFINITY, Some(1.)),
        None
    );
    assert_eq!(
        embedding::physical_to_logical_points(100., Some(f32::MIN_POSITIVE)),
        None
    );
    assert_eq!(
        embedding::physical_to_logical_points(-100., Some(f32::MIN_POSITIVE)),
        None
    );
}

#[test]
fn paired_scalar_vectors_replay_to_canonical_expectations() {
    let all = vectors::scalar_vectors();
    assert_eq!(all.len(), 18);
    let mut reports = Vec::new();
    for vector in all {
        reports.push(
            vectors::validate_scalar_vector(vector, target())
                .unwrap_or_else(|error| panic!("{error}")),
        );
    }

    let by_id = |id: &str| {
        reports
            .iter()
            .find(|report| report.vector_id == id)
            .unwrap()
    };
    for id in [
        "scalar-pointer-dpi-100",
        "scalar-pointer-dpi-125",
        "scalar-pointer-dpi-fallback",
    ] {
        let report = by_id(id);
        assert!((report.normalized.unwrap() - 0.5).abs() <= vectors::VECTOR_EPSILON);
        assert_eq!(report.wire, Some(json!(0.5)));
    }
    let rejected = by_id("scalar-pointer-rejects-nonfinite-dpi-output");
    assert_eq!(rejected.wire, Some(json!(0.25)));
    assert_eq!(
        rejected.end,
        Some(control::ScalarGestureEnd::Commit { changed: false })
    );
    assert!(
        rejected
            .errors
            .iter()
            .any(|error| error.contains("Non-finite vector pointer"))
    );
    assert_eq!(
        by_id("scalar-keyboard-fine-and-reserved").wire,
        Some(json!(0.501))
    );
    assert_eq!(
        by_id("scalar-wheel-fractional-fine").wire,
        Some(json!(0.2545))
    );
    assert_eq!(by_id("scalar-typed-decimal-comma").wire, Some(json!(0.625)));
    assert_eq!(by_id("scalar-focus-cancel-implicit").wire, None);
    assert_eq!(by_id("scalar-discrete-fine-step").wire, Some(json!(3)));
    assert_eq!(
        by_id("scalar-discrete-wheel-accumulates").wire,
        Some(json!(5))
    );
    assert_eq!(
        by_id("scalar-discrete-wheel-boundary").wire,
        Some(json!(15))
    );

    let superseded = by_id("scalar-host-supersession-wins");
    assert_eq!(superseded.wire, Some(json!(0.7)));
    assert!(superseded.end.is_none());
    assert!(
        superseded
            .errors
            .iter()
            .filter(|error| error.contains("Stale Forge scalar"))
            .count()
            >= 2
    );

    let serialized = serde_json::to_value(&reports).unwrap();
    assert_eq!(serialized[0]["vector_id"], "scalar-pointer-dpi-100");
    let serialized_superseded = serialized
        .as_array()
        .unwrap()
        .iter()
        .find(|report| report["vector_id"] == "scalar-host-supersession-wins")
        .unwrap();
    assert_eq!(serialized_superseded["end"], Value::Null);
}

#[test]
fn rotary_vectors_cover_host_backed_extended_controls_and_responsive_flow() {
    let report = vectors::validate_rotary_control_vectors(target())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(report.host_backed_keys.len(), 7);
    assert_eq!(report.controls.len(), 7);
    assert_eq!(report.extended_reference_controls.len(), 6);
    assert_eq!(
        report
            .controls
            .iter()
            .map(|control| control.key)
            .collect::<Vec<_>>(),
        vec![
            "filter1.cutoff",
            "filter2.cutoff",
            "osc1.pos",
            "osc2.pos",
            "osc1.level",
            "osc2.level",
            "glide.time",
        ]
    );
    for control in report
        .controls
        .iter()
        .chain(&report.extended_reference_controls)
    {
        assert!(!control.caption.is_empty());
        assert!(control.accessibility_label.starts_with(control.caption));
        assert!(!control.accessibility_help.is_empty());
        assert!(control.keyboard_changed);
        assert!(control.drag_changed);
        assert!(control.typed_changed);
        assert!(control.cancel_restored);
        assert!(control.supersede_rejected);
        assert!(control.minimum.layout.diameter >= 56.);
        assert!(control.compact.layout.diameter >= 60.);
        assert!(control.expanded.layout.diameter >= 76.);
    }
    let cutoff = &report.controls[0];
    assert_eq!(cutoff.caption, "Cutoff");
    assert_eq!(cutoff.typed_input, "1.25 kHz");
    assert!(cutoff.typed_readout.contains("kHz"));
    let glide = report
        .controls
        .iter()
        .find(|control| control.key == "glide.time")
        .unwrap();
    assert_eq!(glide.caption, "Glide time");
    assert!(glide.typed_readout.contains("ms"));
    let step = report
        .extended_reference_controls
        .iter()
        .find(|control| control.key == "lfo1.step.1.value")
        .unwrap();
    assert_eq!(step.caption, "Step 1");
    assert_eq!(step.typed_input, "0.25");
    let bend = report
        .extended_reference_controls
        .iter()
        .find(|control| control.key == "env1.attack_curve")
        .unwrap();
    assert_eq!(bend.caption, "Attack bend");
    assert!(bend.typed_changed);
    assert!(report.matrix_depth_cancellation.cancel_restored);
    assert!(
        report
            .matrix_depth_cancellation
            .implicit_representation_restored
    );
    assert_eq!(report.matrix_depth_cancellation.restored_readout, "0.320");

    assert_eq!(report.simultaneous.keys.len(), 7);
    assert!(
        report
            .simultaneous
            .committed_changed
            .iter()
            .all(|changed| *changed)
    );
    assert!(report.independent_instances.both_committed_changed);
    assert_ne!(
        report.independent_instances.first_normalized,
        report.independent_instances.second_normalized
    );
    assert_eq!(report.flow.compact_wide.columns, 7);
    assert_eq!(report.flow.compact_narrow.columns, 4);
    assert_eq!(report.flow.compact_too_narrow.columns, 1);
    assert_eq!(report.flow.expanded_wide.required_width, 580.);
}

#[test]
fn playable_direct_vectors_replay_visual_patch_and_modulation_witnesses() {
    let all = vectors::direct_vectors();
    assert_eq!(all.len(), 9);
    let mut reports = Vec::new();
    for vector in all {
        reports.push(
            vectors::validate_direct_vector(vector, target())
                .unwrap_or_else(|error| panic!("{error}")),
        );
    }
    let by_id = |id: &str| {
        reports
            .iter()
            .find(|report| report.vector_id == id)
            .unwrap()
    };

    let osc = by_id("direct-osc1-waveform-drag");
    assert_eq!(osc.normalized["osc1.pos"], 0.625);
    assert_eq!(osc.last_touched, Some("osc1.pos"));
    assert_ne!(osc.visual_before, osc.visual_after);
    assert_eq!(osc.visual_after["position"], json!(0.625));

    let env = by_id("direct-env1-decay-sustain-drag");
    assert!((env.normalized["env1.sustain"] - 0.600000011920929).abs() < 1e-12);
    assert!(env.errors.is_empty());
    assert_ne!(env.visual_before["handle"], env.visual_after["handle"]);

    let filter = by_id("direct-filter1-response-drag-routed");
    assert_eq!(filter.last_touched, Some("filter1.cutoff"));
    assert_eq!(filter.routes.len(), 1);
    assert_eq!(filter.routes[0]["source"], "lfo1");
    assert_eq!(filter.routes[0]["destination"], "filter1.cutoff");
    assert_ne!(filter.visual_before, filter.visual_after);

    let cancel = by_id("direct-filter1-response-cancel-routed");
    assert_eq!(cancel.patch_before, cancel.patch_after);
    assert_eq!(cancel.visual_before, cancel.visual_after);
    assert_eq!(cancel.last_touched, None);

    let env_cancel = by_id("direct-env1-decay-sustain-cancel");
    assert_eq!(env_cancel.patch_before, env_cancel.patch_after);
    assert_eq!(env_cancel.visual_before, env_cancel.visual_after);
    assert_eq!(env_cancel.last_touched, None);

    let env_scaled = by_id("direct-env1-decay-sustain-scaled-pointer");
    assert_eq!(env_scaled.errors, Vec::<String>::new());
    assert!((env_scaled.normalized["env1.decay"] - 0.6275171274276365).abs() < 1e-12);
    assert!((env_scaled.normalized["env1.sustain"] - 0.600000011920929).abs() < 1e-12);
    assert_eq!(env_scaled.visual_after, env.visual_after);

    let filter_scaled = by_id("direct-filter1-response-scaled-pointer");
    assert!((filter_scaled.normalized["filter1.cutoff"] - 0.6663233347786729).abs() < 1e-12);
    assert!((filter_scaled.normalized["filter1.resonance"] - 0.35).abs() < 1e-9);
    assert_eq!(filter_scaled.visual_after, filter.visual_after);
    assert_eq!(filter_scaled.last_touched, Some("filter1.cutoff"));

    let filter_stale = by_id("direct-filter1-response-stale-owner-refusal");
    assert_eq!(filter_stale.end, None);
    assert_eq!(filter_stale.errors.len(), 2);
    assert!(
        filter_stale
            .errors
            .iter()
            .all(|error| error.contains("Stale Forge"))
    );
    assert_eq!(filter_stale.normalized["filter1.cutoff"], 0.8);
    assert_eq!(filter_stale.normalized["filter1.resonance"], 0.1);

    let env_stale = by_id("direct-env1-decay-sustain-stale-owner-refusal");
    assert_eq!(env_stale.end, None);
    assert_eq!(env_stale.errors.len(), 2);
    assert!(
        env_stale
            .errors
            .iter()
            .all(|error| error.contains("Stale Forge"))
    );
    assert_eq!(env_stale.normalized["env1.decay"], 0.7);
    assert_eq!(env_stale.normalized["env1.sustain"], 0.3);
}

#[test]
fn topology_vectors_replay_patch_structural_preview_and_feedback_witnesses() {
    let all = vectors::topology_vectors();
    assert_eq!(all.len(), 6);
    let mut reports = Vec::new();
    for vector in all {
        reports.push(
            vectors::validate_topology_vector(vector, target())
                .unwrap_or_else(|error| panic!("{error}")),
        );
    }
    let by_id = |id: &str| {
        reports
            .iter()
            .find(|report| report.vector_id == id)
            .unwrap()
    };

    let routing = by_id("topology-routing-depth-override-feedback");
    let route = routing.stages[1]
        .routes
        .iter()
        .find(|row| row.slot == 2)
        .unwrap();
    assert_eq!(route.destination, "osc1.pos");
    assert!(route.depth_overridden);
    assert!((route.base_depth - 0.24).abs() < 1e-12);
    assert!((route.depth - 0.278).abs() < 1e-9);
    assert!(
        routing
            .stages
            .iter()
            .all(|stage| stage.preview_bytes.is_some())
    );
    assert_eq!(routing.patch_after, routing.patch_before);
    assert_eq!(routing.stages[2].patch, routing.patch_before);
    let routing_depths = routing.stages[1].visual["route_depths"].as_array().unwrap();
    assert!(
        routing_depths
            .iter()
            .any(|row| (row["depth"].as_f64().unwrap() - 0.278).abs() < 1e-9)
    );

    let stale_route = by_id("topology-routing-depth-stale-route-invalidates");
    assert!(
        stale_route
            .errors
            .iter()
            .any(|error| error.contains("Missing Forge control"))
    );
    assert!(
        stale_route.stages[1].patch["set"]
            .get("matrix.2.depth")
            .is_some()
    );
    assert!(
        stale_route.stages[2].patch["set"]
            .get("matrix.2.depth")
            .is_none()
    );
    assert_eq!(stale_route.stages[3].patch, stale_route.stages[2].patch);
    assert_ne!(stale_route.patch_after, stale_route.patch_before);

    let rhythm = by_id("topology-rhythmic-lfo-pattern-edit-cancel");
    let edited = &rhythm.stages[rhythm.stages.len() - 2];
    assert_eq!(
        edited.patch["set"]["lfo1.pattern"]["mode"],
        json!("continuous")
    );
    assert_eq!(
        edited.patch["set"]["lfo1.pattern"]["steps"][0]["length"],
        json!("1/2D")
    );
    assert_eq!(
        edited.patch["set"]["lfo1.pattern"]["steps"][1]["rate"],
        json!("1/8T")
    );
    assert_eq!(
        edited.patch["set"]["lfo1.pattern"]["steps"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(
        rhythm.stages.last().unwrap().patch,
        json!({"version":1,"set":{}})
    );
    assert_eq!(rhythm.patch_after, rhythm.patch_before);
    assert_eq!(edited.visual["lfo1_pattern"]["continuous"], json!(true));
    assert_eq!(
        edited.visual["lfo1_pattern"]["steps"][0]["length"],
        json!("1/2D")
    );

    let preset = by_id("topology-preset-search-audition-cancel");
    assert!(
        preset.stages[0]
            .search_results
            .iter()
            .any(|name| name == "Wobble 1/8T")
    );
    assert_eq!(preset.stages[1].patch["preset"], json!("Wobble 1/8T"));
    assert_eq!(
        preset.stages[1].request.as_ref().unwrap()["replace"],
        json!(true)
    );
    assert!((preset.stages[2].patch["set"]["osc1.pos"].as_f64().unwrap() - 0.55).abs() < 1e-12);
    assert_eq!(preset.stages[3].patch, json!({"version":1,"set":{}}));
    assert_eq!(preset.patch_after, preset.patch_before);
    assert_eq!(preset.stages[1].visual["preset"], json!("Wobble 1/8T"));

    let preset_browser = by_id("topology-preset-browser-wrap-choose-cancel");
    assert_eq!(preset_browser.stages[1].name, "Night Crane");
    assert_eq!(preset_browser.stages[2].name, "Wobble 1/8T");
    assert_eq!(
        preset_browser.stages[2].browser["cursor_position"],
        json!(1)
    );
    assert_eq!(preset_browser.stages[5].name, "Cloud Map");
    assert_eq!(preset_browser.stages[5].browser["query"], json!(""));
    assert_eq!(preset_browser.patch_after, json!({"version":1,"set":{}}));

    let macros = by_id("topology-macro-performance-feedback");
    let final_stage = &macros.stages[macros.stages.len() - 2];
    assert_eq!(final_stage.patch["set"]["lfo1.sync"], json!("1/16"));
    assert!((final_stage.patch["set"]["matrix.1.depth"].as_f64().unwrap() - 0.75).abs() < 1e-12);
    assert!((final_stage.patch["set"]["osc1.pos"].as_f64().unwrap() - 0.625).abs() < 1e-12);
    assert_eq!(final_stage.grit, Some(0.5));
    assert_eq!(final_stage.last_touched, Some("osc1.pos"));
    assert!(
        final_stage.routes.iter().any(|row| row.slot == 1
            && row.destination == "filter1.cutoff"
            && row.depth_overridden)
    );
    assert_eq!(final_stage.request.as_ref().unwrap()["grit"], json!(0.5));
    assert_eq!(final_stage.visual["performance"]["grit"], json!(0.5));
    assert_eq!(
        final_stage.visual["performance"]["matrix_depth"],
        json!(0.5)
    );
    assert_eq!(
        final_stage.visual["performance"]["filter_drive"],
        json!(9.0)
    );
    assert_eq!(
        final_stage.visual["performance"]["oscillator_position"],
        json!(0.625)
    );
    assert_eq!(macros.stages.last().unwrap().patch, macros.patch_before);
    assert_eq!(macros.patch_after, macros.patch_before);

    let serialized = serde_json::to_value(&reports).unwrap();
    assert_eq!(serialized.as_array().unwrap().len(), 6);
    assert_eq!(serialized[5]["stages"][3]["grit"], json!(0.5));
}

#[test]
fn stale_apply_fixture_refuses_stale_revision_and_foreign_patch_before_use() {
    let report =
        vectors::validate_stale_apply_fixture(target()).unwrap_or_else(|error| panic!("{error}"));
    assert_ne!(report.opening_patch, report.edited_patch);
    assert!(report.edited_patch["set"].get("matrix.1.depth").is_some());
    assert!(report.edited_patch["set"].get("lfo1.pattern").is_some());
    assert!(report.stale_revision_error.contains("revision"));
    assert!(report.foreign_patch_error.contains("patch changed"));
    assert!(report.dirty_preserved);
    let serialized = serde_json::to_value(&report).unwrap();
    assert!(serialized["opening_patch"].is_object());
    assert!(serialized["edited_patch"].is_object());
}

#[test]
fn factory_modification_is_whole_patch_semantics_independent_of_local_apply_state() {
    let factory = rizz_dsp::forge::presets::find("Wobble 1/8T").unwrap();
    let patch: Value = serde_json::from_str(&factory.patch_json()).unwrap();
    let mut draft = Draft::new(target(), patch.clone()).unwrap();
    assert_eq!(
        draft.factory_modification(),
        crate::forge::FactoryModification::Unmodified
    );
    assert_eq!(
        draft.factory_accessibility_status(),
        "Wobble 1/8T · factory unmodified"
    );

    draft.set_plain("osc1.pos", 0.625).unwrap();
    assert_eq!(
        draft.factory_modification(),
        crate::forge::FactoryModification::Modified
    );
    assert_eq!(
        draft.factory_accessibility_status(),
        "Wobble 1/8T · modified from factory"
    );

    let selected = crate::forge::Preset {
        name: factory.name.into(),
        patch: patch.clone(),
        mappings: Vec::new(),
    };
    draft.select(&selected).unwrap();
    assert!(draft.dirty(), "selection remains local until host Apply");
    assert_eq!(
        draft.edit_state(),
        crate::forge::ForgeEditState::LocalChanges
    );
    assert_eq!(
        draft.factory_modification(),
        crate::forge::FactoryModification::Unmodified
    );

    draft.set_plain("osc1.pos", 0.625).unwrap();
    draft.cancel();
    assert_eq!(
        draft.factory_modification(),
        crate::forge::FactoryModification::Unmodified
    );

    let mut representation = patch.clone();
    let removable = DESCRIPTORS
        .iter()
        .find(|descriptor| {
            representation["set"]
                .get(descriptor.key)
                .is_some_and(|value| *value == initial(descriptor))
        })
        .expect("factory fixture should contain one explicit default");
    representation["set"]
        .as_object_mut()
        .unwrap()
        .remove(removable.key);
    let representation_draft = Draft::new(target(), representation).unwrap();
    assert_eq!(
        representation_draft.factory_modification(),
        crate::forge::FactoryModification::Unmodified,
        "representation-only absence of an unchanged default is not a modification"
    );

    let custom = Draft::new(
        target(),
        json!({"version":1,"preset":"User sound","set":{},"route":[]}),
    )
    .unwrap();
    assert_eq!(
        custom.factory_modification(),
        crate::forge::FactoryModification::Custom
    );
}

#[test]
fn factory_browser_vectors_cover_selection_edit_cancel_focus_hierarchy_and_resize() {
    let report = vectors::validate_factory_browser_vectors(target())
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(report.compact.compact);
    assert!(!report.expanded.compact);
    assert_eq!(report.focus_order, [2, 3, 4]);
    assert_eq!(report.hierarchy.len(), 3);
    assert!(report.explicit_choice_cleared_query);
    assert!(report.explicit_choice_cleared_cursor);
    assert_eq!(report.clear_restore_match_index, 0);
    assert!(report.clear_restored_selected_cursor);
    assert!(report.clear_kept_draft_patch);
    assert!(report.stale_out_of_range_rejected);
    assert!(report.stale_mismatched_in_range_rejected);
    assert!(report.stale_rejection_preserved_patch);
    assert!(report.cancel_restored_opening_patch);
    assert!(report.narrow_width_rejected);
    assert!(report.short_height_rejected);
    assert!(report.edited_status.contains("modified from factory"));
    assert!(report.canceled_status.contains("factory unmodified"));
    assert!(
        report
            .row_activation_contract
            .contains("choose_match_named")
    );
}

#[test]
fn session_workflow_vector_covers_factory_edit_switch_cancel_and_reopen() {
    let report =
        vectors::validate_session_workflow(target()).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(report.opening_status, "Wobble 1/8T · saved patch");
    assert_eq!(report.edited_status, "Wobble 1/8T · local changes");
    assert!(report.cancel_restored_opening_patch);
    assert_eq!(report.reopened_status, "Deep Diction · saved patch");
    assert!((report.reopened_scalar_normalized - 0.625).abs() < vectors::VECTOR_EPSILON);
    assert!(report.stale_editor_apply_rejected);
}

#[test]
fn accessibility_vectors_cover_fallback_labels_focus_order_and_typed_entries() {
    let report =
        vectors::validate_accessibility_vectors(target()).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(report.sections.len(), 17);
    assert_eq!(report.controls.len(), 8);
    assert_eq!(report.typed_entry_vectors.len(), 5);
    assert_eq!(report.editable_value_vectors.len(), 5);
    assert_eq!(report.sections[0].title, "Voice");
    assert_eq!(report.sections[0].caption, "Voice and routing");
    assert_eq!(report.sections[0].control_keys[0], "glide.time");
    assert_eq!(
        report.focus_contract.section_order,
        "ControlSection::ALL ascending"
    );
    assert!(
        report
            .action_contract
            .range_value
            .contains("normalized wire position")
    );
    assert!(
        report
            .action_contract
            .editable_value
            .contains("canonical readout text")
    );

    let cutoff_announcement = report
        .editable_value_vectors
        .iter()
        .find(|vector| vector.vector_id == "scalar-typed-unit-scaled")
        .unwrap();
    assert_eq!(cutoff_announcement.before_readout, "1.000 kHz");
    assert_eq!(cutoff_announcement.after_readout, "2.000 kHz");
    assert_eq!(cutoff_announcement.value_announcement, "2.000 kHz");
    let choice_announcement = report
        .editable_value_vectors
        .iter()
        .find(|vector| vector.vector_id == "scalar-typed-choice-retry")
        .unwrap();
    assert_eq!(choice_announcement.before_readout, "low");
    assert_eq!(choice_announcement.value_announcement, "band");

    let position = report
        .controls
        .iter()
        .find(|control| control.key == "osc1.pos")
        .unwrap();
    assert_eq!(position.role, "slider");
    assert_eq!(position.fallback_label, "Oscillator 1 · osc1.pos");
    assert_eq!(position.default_readout, "0.000");
    assert_eq!(position.normalized_step, 0.01);

    let unison = report
        .controls
        .iter()
        .find(|control| control.key == "osc1.unison")
        .unwrap();
    assert_eq!(unison.role, "spin-button");
    assert_eq!(unison.default_readout, "1");

    let mode = report
        .controls
        .iter()
        .find(|control| control.key == "filter1.mode")
        .unwrap();
    assert_eq!(mode.role, "choice");
    assert_eq!(mode.default_readout, "low");

    let matrix = report
        .controls
        .iter()
        .find(|control| control.key == "matrix.1.depth")
        .unwrap();
    assert_eq!(matrix.section_caption, None);
    assert_eq!(matrix.fallback_label, "Modulation matrix · matrix.1.depth");

    assert!(
        report
            .typed_entry_vectors
            .contains(&"scalar-typed-choice-retry")
    );

    assert_eq!(report.rotary_surface.ordered_keys.len(), 7);
    assert_eq!(report.rotary_surface.controls.len(), 7);
    let first = &report.rotary_surface.controls[0];
    assert_eq!(first.key, "filter1.cutoff");
    assert_eq!(first.previous_focus_key, "glide.time");
    assert_eq!(first.next_focus_key, "filter2.cutoff");
    assert_eq!(first.default_readout, "1.000 kHz");
    assert_eq!(first.typed_input, "1.25 kHz");
    assert_eq!(first.typed_readout, "1.250 kHz");
    assert_eq!(first.value_announcement, "1.250 kHz");
    assert!(first.invalid_rejected);
    assert!(first.invalid_retry_committed);
    assert!(first.fine_step_is_tighter);
    assert!(first.fine_step_delta < first.coarse_step_delta);
    assert!(first.escape_cancel_restored);
    assert!(first.reset_restored_default);
    let last = report.rotary_surface.controls.last().unwrap();
    assert_eq!(last.key, "glide.time");
    assert_eq!(last.previous_focus_key, "osc2.level");
    assert_eq!(last.next_focus_key, "filter1.cutoff");
    assert_eq!(last.typed_readout, "250.0 ms");
    assert!(report.rotary_surface.tab_order.contains("wrap"));
    assert!(report.rotary_surface.tab_order.contains("Escape leaves"));
    for control in &report.rotary_surface.controls {
        assert!(control.invalid_rejected, "{}", control.key);
        assert!(control.invalid_retry_committed, "{}", control.key);
        assert!(control.fine_step_is_tighter, "{}", control.key);
        assert!(control.escape_cancel_restored, "{}", control.key);
        assert!(control.reset_committed, "{}", control.key);
        assert!(control.reset_restored_default, "{}", control.key);
        assert_eq!(control.value_announcement, control.typed_readout);
    }

    let serialized = serde_json::to_value(&report).unwrap();
    assert_eq!(serialized["sections"].as_array().unwrap().len(), 17);
    assert!(serialized["focus_contract"]["host_owned"].is_array());
    assert_eq!(
        serialized["rotary_surface"]["controls"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    assert_eq!(
        serialized["editable_value_vectors"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
}

#[test]
fn control_sections_cover_deep_navigation_in_canonical_order() {
    use control::ControlSection;
    assert_eq!(ControlSection::ALL.len(), 17);
    assert_eq!(ControlSection::Voice.title(), "Voice");
    assert_eq!(
        ControlSection::Voice.accessibility_caption(),
        "Voice and routing"
    );
    assert_eq!(ControlSection::Steps4.title(), "Steps 4");
    assert_eq!(
        ControlSection::Steps4.accessibility_caption(),
        "LFO 4 steps"
    );
    assert_eq!(ControlSection::Macros.title(), "Macros");
    assert_eq!(
        ControlSection::Macros.accessibility_caption(),
        "Performance macros"
    );

    let counts = [
        (ControlSection::Voice, 6),
        (ControlSection::Oscillator1, 11),
        (ControlSection::Oscillator2, 11),
        (ControlSection::Filter1, 7),
        (ControlSection::Filter2, 7),
        (ControlSection::Envelope1, 8),
        (ControlSection::Envelope2, 8),
        (ControlSection::Envelope3, 8),
        (ControlSection::Lfo1, 12),
        (ControlSection::Lfo2, 12),
        (ControlSection::Lfo3, 12),
        (ControlSection::Lfo4, 12),
        (ControlSection::Steps1, 64),
        (ControlSection::Steps2, 64),
        (ControlSection::Steps3, 64),
        (ControlSection::Steps4, 64),
        (ControlSection::Macros, 8),
    ];
    for (section, count) in counts {
        assert_eq!(section.controls().count(), count, "{}", section.title());
    }

    assert_eq!(
        ControlSection::Voice
            .controls()
            .map(|d| d.key)
            .collect::<Vec<_>>(),
        [
            "glide.time",
            "mode",
            "polyphony",
            "routing",
            "glide.trigger",
            "glide.type"
        ]
    );
    assert_eq!(
        control::control_section("lfo1.rate"),
        Some(ControlSection::Lfo1)
    );
    assert_eq!(
        control::control_section("lfo1.step.32.glide"),
        Some(ControlSection::Steps1)
    );
    assert_eq!(control::control_section("matrix.1.depth"), None);
    assert_eq!(control::control_section("unknown.key"), None);

    let matrix = rizz_dsp::forge::params::DESCRIPTORS
        .iter()
        .filter(|d| d.key.starts_with("matrix."))
        .count();
    let grouped = rizz_dsp::forge::params::DESCRIPTORS
        .iter()
        .filter(|d| control::control_section(d.key).is_some())
        .count();
    assert_eq!(matrix, 16);
    assert_eq!(grouped + matrix, rizz_dsp::forge::params::DESCRIPTORS.len());
}

#[test]
fn scalar_control_preserves_discrete_types_and_entry_text() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let unison = control::ScalarControl::bind(&d, "osc1.unison").unwrap();
    assert_eq!(unison.role(), control::Role::SpinButton);
    assert!(unison.apply(&mut d, control::Gesture::Step(1.)).unwrap());
    assert_eq!(d.value("osc1.unison"), Some(json!(2)));
    let unison = control::ScalarControl::bind(&d, "osc1.unison").unwrap();
    assert_eq!(unison.readout(), "2");
    assert!(
        unison
            .apply(&mut d, control::Gesture::Type("16".into()))
            .unwrap()
    );
    assert_eq!(d.value("osc1.unison"), Some(json!(16)));

    let cascade = control::ScalarControl::bind(&d, "filter1.cascade").unwrap();
    assert_eq!(cascade.role(), control::Role::CheckBox);
    assert!(
        cascade
            .apply(&mut d, control::Gesture::Type("on".into()))
            .unwrap()
    );
    assert_eq!(d.value("filter1.cascade"), Some(json!(true)));
    let cascade = control::ScalarControl::bind(&d, "filter1.cascade").unwrap();
    assert_eq!(cascade.readout(), "On");

    let table = control::ScalarControl::bind(&d, "osc2.table").unwrap();
    assert_eq!(table.role(), control::Role::Choice);
    assert!(
        table
            .apply(&mut d, control::Gesture::SetPosition(1.))
            .unwrap()
    );
    assert_eq!(d.value("osc2.table"), Some(json!("White Rapids")));
    let table = control::ScalarControl::bind(&d, "osc2.table").unwrap();
    assert_eq!(table.readout(), "White Rapids");
    assert!(
        table
            .apply(&mut d, control::Gesture::Type("Basic".into()))
            .unwrap()
    );
    assert_eq!(d.value("osc2.table"), Some(json!("Basic")));
    assert!(
        table
            .apply(&mut d, control::Gesture::Type("basic".into()))
            .is_err()
    );
}

#[test]
fn lfo_preview_uses_canonical_modulator_and_hides_rate_patterns() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let shape = analysis::LfoShape::read(&d, 1).unwrap();
    let samples = shape.waveform(256).unwrap();
    assert!(samples[0].abs() < 0.02);
    assert!(samples.iter().copied().fold(0., f32::max) > 0.95);
    assert!(samples.iter().copied().fold(0., f32::min) < -0.95);
    let sparse = shape.waveform(33).unwrap();
    assert!(sparse[1] > 0.999);
    assert!(sparse[4].abs() < 0.001);

    d.set("lfo1.bipolar", json!(false)).unwrap();
    let samples = analysis::LfoShape::read(&d, 1)
        .unwrap()
        .waveform(256)
        .unwrap();
    assert!(samples.iter().all(|v| (0.0..=1.0).contains(v)));
    assert!(samples.iter().copied().fold(0., f32::max) > 0.95);

    let steps: Vec<_> = ["1/4", "1/8"]
        .iter()
        .map(|rate| json!({"length":"1/2","rate":rate}))
        .collect();
    d.pattern("lfo1.pattern", Some(json!({"mode":"reset","steps":steps})))
        .unwrap();
    assert!(
        analysis::LfoShape::read(&d, 1)
            .unwrap()
            .waveform(256)
            .is_none()
    );
}

#[test]
fn rate_pattern_shape_exposes_canonical_structure_without_waveform_synthesis() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    assert!(analysis::RatePatternShape::read(&d, 1).is_none());
    let steps: Vec<_> = [("1/2", "1/4"), ("1/4", "hold"), ("1/8T", "1/16")]
        .iter()
        .map(|(length, rate)| json!({"length":length,"rate":rate}))
        .collect();
    d.pattern(
        "lfo1.pattern",
        Some(json!({"mode":"continuous","steps":steps})),
    )
    .unwrap();

    let pattern = analysis::RatePatternShape::read(&d, 1).unwrap();
    assert!(pattern.continuous);
    assert_eq!(pattern.mode_label(), "continuous");
    assert_eq!(pattern.steps.len(), 3);
    assert_eq!(pattern.total_ticks(), 1920 + 960 + 320);
    assert_eq!(pattern.steps[0].length, "1/2");
    assert_eq!(pattern.steps[0].length_ticks, 1920);
    assert_eq!(pattern.steps[1].rate, "hold");

    let omitted_mode = Draft::new(
        target(),
        json!({"version":1,"set":{"lfo1.pattern":{"steps":[{"length":"1/2","rate":"1/4"}]}}}),
    )
    .unwrap();
    let pattern = analysis::RatePatternShape::read(&omitted_mode, 1).unwrap();
    assert!(!pattern.continuous);
    assert_eq!(pattern.mode_label(), "reset");
}

#[test]
fn lfo_preview_preserves_integer_step_count() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    d.set("lfo1.shape", json!("steps")).unwrap();
    d.set("lfo1.count", json!(3)).unwrap();
    d.set_plain("lfo1.step.1.value", 1.).unwrap();
    d.set_plain("lfo1.step.2.value", -1.).unwrap();
    d.set_plain("lfo1.step.3.value", 0.5).unwrap();

    let samples = analysis::LfoShape::read(&d, 1)
        .unwrap()
        .waveform(25)
        .unwrap();
    assert_eq!(samples[0], 1.);
    assert_eq!(samples[1], -1.);
    assert_eq!(samples[2], 0.5);
}

#[test]
fn fast_lfo_preview_avoids_temporal_aliasing() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    d.set("lfo1.sync", json!("1/64T")).unwrap();
    let samples = analysis::LfoShape::read(&d, 1)
        .unwrap()
        .waveform(256)
        .unwrap();
    let peaks = (1..samples.len() - 1)
        .filter(|&i| {
            samples[i] > 0.9 && samples[i] > samples[i - 1] && samples[i] >= samples[i + 1]
        })
        .count();
    assert_eq!(peaks, 8);
}

#[test]
fn delayed_fast_lfo_preview_separates_waveform_and_gate() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    d.set("lfo1.sync", json!("1/16")).unwrap();
    d.set_plain("lfo1.delay", 1.).unwrap();
    d.set_plain("lfo1.fade", 1.).unwrap();
    let shape = analysis::LfoShape::read(&d, 1).unwrap();
    let waveform = shape.waveform(256).unwrap();
    assert!(waveform.iter().copied().fold(0., f32::max) > 0.95);
    assert!(waveform.iter().copied().fold(0., f32::min) < -0.95);

    let gate = shape.gate(96).unwrap();
    assert_eq!(gate[0], 0.);
    assert_eq!(gate[95], 1.);
    assert!(gate.iter().any(|v| *v > 0. && *v < 1.));
}

#[test]
fn live_route_feedback_uses_current_patch_and_depth_override() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    d.route(
        2,
        Some(json!({"slot":2,"source":"env1","dest":"osc1.pos","depth":-0.25})),
    )
    .unwrap();
    d.route(
        1,
        Some(json!({"slot":1,"source":"lfo1","via":"wheel","dest":"osc1.pos","depth":0.5})),
    )
    .unwrap();

    let rows = d.routes_to("osc1.pos");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].slot, 1);
    assert_eq!(rows[0].source, "lfo1");
    assert_eq!(rows[0].via, Some("wheel"));
    assert_eq!(rows[0].depth, 0.5);
    assert!(!rows[0].depth_overridden);
    assert_eq!(rows[1].slot, 2);
    assert_eq!(rows[0].destination, "osc1.pos");
    assert!(d.routes_to("filter1.cutoff").is_empty());
    let driven = d.routes_from("lfo1");
    assert_eq!(driven.len(), 1);
    assert_eq!(driven[0].destination, "osc1.pos");
    assert!(d.routes_from("env2").is_empty());
    assert!(d.routes_via("lfo1").is_empty());
    let scaled = d.routes_via("wheel");
    assert_eq!(scaled.len(), 1);
    assert_eq!(scaled[0].source, "lfo1");
    assert_eq!(scaled[0].destination, "osc1.pos");

    d.set_plain("matrix.1.depth", -0.75).unwrap();
    let rows = d.routes_to("osc1.pos");
    assert_eq!(rows[0].base_depth, 0.5);
    assert_eq!(rows[0].depth, -0.75);
    assert!(rows[0].depth_overridden);

    d.route(1, None).unwrap();
    let rows = d.routes_to("osc1.pos");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].slot, 2);
}

#[test]
fn modulation_travel_uses_source_polarity_via_and_clamped_route_sum() {
    let opening = json!({
        "version":1,
        "set":{"filter1.cutoff":0.5,"lfo1.bipolar":false},
        "route":[
            {"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":-0.4},
            {"slot":2,"source":"constant","dest":"filter1.cutoff","depth":0.1}
        ]
    });
    let d = Draft::new(target(), opening).unwrap();
    let travel = d.modulation_travel("filter1.cutoff").unwrap();
    assert_eq!(travel.base, 0.5);
    assert!((travel.low - 0.2).abs() < 1e-12);
    assert!((travel.high - 0.6).abs() < 1e-12);

    let opening = json!({
        "version":1,
        "set":{"filter1.cutoff":0.5},
        "route":[{"slot":1,"source":"env1","via":"bend","dest":"filter1.cutoff","depth":0.3}]
    });
    let d = Draft::new(target(), opening).unwrap();
    let travel = d.modulation_travel("filter1.cutoff").unwrap();
    assert!((travel.low - 0.2).abs() < 1e-12);
    assert!((travel.high - 0.8).abs() < 1e-12);
}

#[test]
fn modulation_travel_honors_depth_override_and_clamps_to_normalized_bounds() {
    let opening = json!({
        "version":1,
        "set":{"filter1.cutoff":0.5,"matrix.1.depth":0.9},
        "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.2}]
    });
    let d = Draft::new(target(), opening).unwrap();
    let travel = d.modulation_travel("filter1.cutoff").unwrap();
    assert_eq!(travel.base, 0.5);
    assert_eq!(travel.low, 0.);
    assert_eq!(travel.high, 1.);
    assert!(d.modulation_travel("filter1.mode").is_none());
    assert!(d.modulation_travel("osc1.pos").is_none());
}

#[test]
fn draft_preview_tracks_scalar_structural_and_cancel_revisions() {
    let t = target();
    let opening = json!({"version":1,"set":{}});
    let mut d = Draft::new(t, opening.clone()).unwrap();
    {
        let preview = d.preview();
        assert_eq!(preview.target(), t);
        assert_eq!(preview.edit_revision(), 0);
        assert_eq!(preview.patch(), &opening);
    }

    d.set_plain("filter1.cutoff", 1250.).unwrap();
    let scalar_revision = d.edit_revision();
    let expected = d.value("filter1.cutoff").unwrap();
    {
        let preview = d.preview();
        assert_eq!(preview.target(), t);
        assert_eq!(preview.edit_revision(), scalar_revision);
        assert_eq!(
            preview.patch()["set"].get("filter1.cutoff"),
            Some(&expected)
        );
    }

    d.set_route_present(1, true).unwrap();
    let structural_revision = d.edit_revision();
    {
        let preview = d.preview();
        assert_eq!(preview.edit_revision(), structural_revision);
        assert_eq!(preview.patch()["route"].as_array().map(Vec::len), Some(1));
    }

    let factory = rizz_dsp::forge::presets::find("Cloud Map").unwrap();
    let preset = Preset::from_factory(factory).unwrap();
    d.select(&preset).unwrap();
    let preset_revision = d.edit_revision();
    {
        let preview = d.preview();
        assert_eq!(preview.edit_revision(), preset_revision);
        assert_eq!(preview.patch(), &preset.patch);
    }

    d.cancel();
    let preview = d.preview();
    assert_ne!(preview.edit_revision(), preset_revision);
    assert_eq!(preview.patch(), &opening);
    assert!(!d.dirty());
}

#[test]
fn exact_reversal_preview_restores_opening_patch_with_new_revision() {
    let opening = json!({"version":1,"set":{}});
    let mut d = Draft::new(target(), opening.clone()).unwrap();
    let opened_revision = d.edit_revision();
    let mut tx = control::ScalarTransaction::begin(&d, "osc1.pos").unwrap();
    tx.change(&mut d, control::Gesture::SetPosition(0.5))
        .unwrap();
    tx.change(&mut d, control::Gesture::SetPosition(0.0))
        .unwrap();
    assert_eq!(
        tx.commit(&mut d).unwrap(),
        control::ScalarGestureEnd::Commit { changed: false }
    );
    assert_ne!(d.edit_revision(), opened_revision);
    let preview = d.preview();
    assert_eq!(preview.edit_revision(), d.edit_revision());
    assert_eq!(preview.patch(), &opening);
}

#[test]
fn embedding_geometry_is_host_advisory_with_unit_scale_fallback() {
    let preference = embedding::EMBEDDING_PREFERENCE;
    assert_eq!(
        preference.preferred_logical_size,
        embedding::LogicalSize::new(1280., 720.)
    );
    assert_eq!(
        preference.minimum_logical_size,
        embedding::LogicalSize::new(420., 280.)
    );
    assert!(preference.resizable);
    assert_eq!(preference.fixed_aspect_ratio, None);

    assert_eq!(embedding::effective_scale_factor(None), 1.);
    assert_eq!(embedding::effective_scale_factor(Some(1.25)), 1.25);
    assert_eq!(embedding::effective_scale_factor(Some(0.)), 1.);
    assert_eq!(embedding::effective_scale_factor(Some(-1.)), 1.);
    assert_eq!(embedding::effective_scale_factor(Some(f32::NAN)), 1.);
    assert_eq!(embedding::effective_scale_factor(Some(f32::INFINITY)), 1.);
}

#[test]
fn bounded_preview_json_covers_canonical_patch_and_rejects_overflow() {
    let mut set = serde_json::Map::new();
    for descriptor in rizz_dsp::forge::params::DESCRIPTORS.iter() {
        let matrix_slot = descriptor
            .key
            .strip_prefix("matrix.")
            .and_then(|key| key.strip_suffix(".depth"))
            .and_then(|slot| slot.parse::<u64>().ok());
        if matrix_slot.is_some_and(|slot| slot > 16) {
            continue;
        }
        set.insert(descriptor.key.into(), initial(descriptor));
    }
    let step = json!({"length":"1/32","rate":"1/32"});
    for key in RATE_PATTERNS {
        set.insert(
            key.into(),
            json!({"mode":"continuous","steps":vec![step.clone();modulation::RatePatternEdit::MAX_STEPS]}),
        );
    }
    let routes: Vec<_> = (1..=16)
        .map(|slot| {
            json!({"slot":slot,"source":"lfo1","via":"velocity","dest":"osc1.pos","depth":-1.})
        })
        .collect();
    let patch = json!({
        "version":1,
        "preset":"Canonical metadata preset name",
        "set":set,
        "route":routes,
    });
    let d = Draft::new(target(), patch.clone()).unwrap();
    let bytes = d.preview().to_bounded_json().unwrap();
    assert!(bytes.len() <= DRAFT_PREVIEW_SERIALIZED_LIMIT);
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), patch);

    let huge = Draft::new(
        target(),
        json!({"version":1,"preset":"x".repeat(DRAFT_PREVIEW_SERIALIZED_LIMIT),"set":{}}),
    )
    .unwrap();
    assert!(huge.preview().to_bounded_json().is_err());
}

#[test]
fn scalar_snapshot_is_scalar_scoped_and_revision_checked() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let revision = d.edit_revision();
    let snapshot = control::ScalarSnapshot::bind(&d, "osc1.pos").unwrap();
    assert_eq!(snapshot.edit_revision(), revision);
    assert_eq!(snapshot.control().plain(), Some(0.));
    snapshot.validate(&d).unwrap();

    d.set_plain("filter1.cutoff", 2400.).unwrap();
    assert!(snapshot.validate(&d).unwrap_err().contains("revision"));
    let rebound = control::ScalarSnapshot::bind(&d, "osc1.pos").unwrap();
    assert_eq!(rebound.control().plain(), Some(0.));
    rebound.validate(&d).unwrap();

    d.set_plain("osc1.pos", 0.62).unwrap();
    assert!(rebound.validate(&d).is_err());
    let edited = control::ScalarSnapshot::bind(&d, "osc1.pos").unwrap();
    assert_eq!(edited.control().plain(), Some(0.62));

    let wrong_target = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        json!({"version":1,"set":{}}),
    )
    .unwrap();
    assert!(
        edited
            .validate(&wrong_target)
            .unwrap_err()
            .contains("target")
    );
}

#[test]
fn scalar_cancel_restore_invalidates_existing_snapshots() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let snapshot = control::ScalarSnapshot::bind(&d, "osc1.pos").unwrap();
    let revision = d.edit_revision();
    let mut tx = control::ScalarTransaction::begin(&d, "osc1.pos").unwrap();
    tx.change(&mut d, control::Gesture::Step(1.)).unwrap();
    assert_ne!(d.edit_revision(), revision);
    tx.cancel(&mut d).unwrap();
    assert_ne!(d.edit_revision(), revision);
    assert!(snapshot.validate(&d).is_err());
    assert_eq!(
        control::ScalarSnapshot::bind(&d, "osc1.pos")
            .unwrap()
            .control()
            .plain(),
        Some(0.)
    );
}

#[test]
fn scalar_control_text_entry_accepts_displayed_units() {
    let cutoff = V1::get("filter1.cutoff").unwrap();
    let one_khz = control::parse(cutoff, "1 kHz").unwrap();
    let plain = cutoff.denormalize(one_khz.as_f64().unwrap()).unwrap();
    assert!((plain - 1000.).abs() < 1e-9);
    let glide = V1::get("glide.time").unwrap();
    let ms = control::parse(glide, "250 ms").unwrap();
    assert_eq!(glide.denormalize(ms.as_f64().unwrap()), Some(0.25));
    let comma = control::parse(glide, "0,25").unwrap();
    assert_eq!(glide.denormalize(comma.as_f64().unwrap()), Some(0.25));
    let position = V1::get("osc1.pos").unwrap();
    assert_eq!(control::parse(position, "0,625").unwrap(), json!(0.625));
    let free_rate = V1::get("lfo1.rate").unwrap();
    let short_k = control::parse(free_rate, "0.02k").unwrap();
    assert!((free_rate.denormalize(short_k.as_f64().unwrap()).unwrap() - 20.).abs() < 1e-9);
    let decay = V1::get("env1.decay").unwrap();
    assert_eq!(control::parse(decay, "1 ms").unwrap(), json!(0.));
    let decimal_khz = control::parse(cutoff, "1,250 kHz").unwrap();
    assert!((cutoff.denormalize(decimal_khz.as_f64().unwrap()).unwrap() - 1250.).abs() < 1e-6);
    assert!(control::parse(cutoff, "20,000 Hz").is_err());
    assert!(control::parse(cutoff, "21,000 Hz").is_err());
    assert!(control::parse(cutoff, "21 kHz").is_err());
}

#[test]
fn envelope_handle_layout_uses_canonical_preview_time_and_keys() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    d.set_plain("env1.attack", 0.1).unwrap();
    d.set_plain("env1.decay", 0.2).unwrap();
    d.set_plain("env1.sustain", 0.5).unwrap();
    d.set_plain("env1.release", 0.4).unwrap();

    let shape = analysis::EnvelopeShape::read(&d, 1);
    let layout = envelope::handle_layout(&shape);
    let total = 0.1 + 0.2 + analysis::EnvelopeShape::PREVIEW_HOLD_S + 0.4;
    assert!((shape.preview_total_seconds() - total).abs() < 1e-5);
    let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
    assert_eq!(layout.len(), 3);
    assert_eq!(layout[0].handle, envelope::EnvelopeHandle::AttackEnd);
    assert!(close(layout[0].x, 0.1 / total));
    assert_eq!(layout[0].level, 1.);
    assert_eq!(layout[1].handle, envelope::EnvelopeHandle::DecayEnd);
    assert!(close(layout[1].x, 0.3 / total));
    assert_eq!(layout[1].level, 0.5);
    assert_eq!(layout[2].handle, envelope::EnvelopeHandle::ReleaseStart);
    assert!(close(layout[2].x, 0.55 / total));
    assert_eq!(layout[2].level, 0.5);

    let decay = envelope::EnvelopeHandle::DecayEnd.keys(1).unwrap();
    assert_eq!(decay.time, "env1.decay");
    assert_eq!(decay.level, Some("env1.sustain"));
    assert_eq!(
        envelope::EnvelopeHandle::ReleaseStart.keys(3).unwrap().time,
        "env3.release"
    );
    assert!(envelope::EnvelopeHandle::AttackEnd.keys(0).is_none());
    assert_eq!(
        envelope::EnvelopeHandle::DecayEnd.accessibility_caption(),
        "decay time and sustain level"
    );
}

#[test]
fn envelope_drag_applies_decay_and_sustain_in_one_revision_and_clamps() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let mut drag =
        envelope::EnvelopeDrag::begin(&d, envelope::EnvelopeHandle::DecayEnd, 1).unwrap();
    let revision = d.edit_revision();

    assert!(drag.change(&mut d, 0.1, -0.2).unwrap());
    assert_eq!(d.edit_revision(), revision + 1);
    assert!((d.plain("env1.decay").unwrap() - 0.3).abs() < 1e-6);
    assert!((d.plain("env1.sustain").unwrap() - 0.6).abs() < 1e-6);
    assert_eq!(d.last_touched(), None);

    assert!(drag.change(&mut d, 100., -10.).unwrap());
    assert_eq!(d.edit_revision(), revision + 2);
    assert!((d.plain("env1.decay").unwrap() - 20.).abs() < 1e-6);
    assert_eq!(d.plain("env1.sustain"), Some(0.));
}

#[test]
fn envelope_drag_exact_reversal_restores_implicit_representation() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let opening = d.patch().clone();
    let revision = d.edit_revision();
    let mut drag =
        envelope::EnvelopeDrag::begin(&d, envelope::EnvelopeHandle::DecayEnd, 1).unwrap();

    assert!(drag.change(&mut d, 0.1, -0.2).unwrap());
    assert!(drag.change(&mut d, 0., 0.).unwrap());
    assert_eq!(
        drag.commit(&mut d).unwrap(),
        control::ScalarGestureEnd::Commit { changed: false }
    );
    assert_ne!(d.edit_revision(), revision);
    assert_eq!(d.patch(), &opening);
    assert!(d.patch()["set"].get("env1.decay").is_none());
    assert!(d.patch()["set"].get("env1.sustain").is_none());
}

#[test]
fn envelope_drag_cancel_restores_both_scalars_without_unrelated_edits() {
    let decay = V1::get("env1.decay").unwrap();
    let decay_wire = json!(decay.normalize(0.35).unwrap());
    let patch = json!({"version":1,"set":{"env1.decay":decay_wire,"env1.sustain":0.63}});
    let mut d = Draft::new(target(), patch).unwrap();
    let mut drag =
        envelope::EnvelopeDrag::begin(&d, envelope::EnvelopeHandle::DecayEnd, 1).unwrap();
    d.set_plain("osc1.pos", 0.4).unwrap();

    assert!(drag.change(&mut d, 0.2, -0.3).unwrap());
    assert_eq!(
        drag.cancel(&mut d).unwrap(),
        control::ScalarGestureEnd::Cancel { restored: true }
    );
    assert_eq!(d.patch()["set"]["env1.decay"], decay_wire);
    assert_eq!(d.patch()["set"]["env1.sustain"], json!(0.63));
    assert_eq!(d.plain("osc1.pos"), Some(0.4));
    assert_eq!(d.last_touched(), Some("osc1.pos"));
}

#[test]
fn stale_envelope_drag_fails_before_any_partial_mutation() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let mut drag =
        envelope::EnvelopeDrag::begin(&d, envelope::EnvelopeHandle::DecayEnd, 1).unwrap();
    d.set_plain("env1.sustain", 0.4).unwrap();
    let before = d.patch().clone();

    let error = drag.change(&mut d, 0.2, -0.3).unwrap_err();
    assert!(error.contains("Stale Forge envelope drag control"));
    assert_eq!(d.patch(), &before);
}

#[test]
fn filter_response_axis_uses_canonical_log_frequency_and_keys() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    d.set("filter1.cutoff", json!(0.44)).unwrap();
    d.set("filter1.resonance", json!(0.63)).unwrap();

    let response = analysis::Response::read(&d, 1);
    assert_eq!(analysis::Response::POINTS, 128);
    assert_eq!(analysis::Response::MIN_HZ, 20.);
    assert_eq!(analysis::Response::MAX_HZ, 20_000.);
    assert_eq!(analysis::Response::RATE, 48_000);
    assert_eq!(analysis::Response::RANGE_DB, 36.);
    for key in ["filter1.cutoff", "filter2.cutoff"] {
        let descriptor = V1::get(key).unwrap();
        assert_eq!(f64::from(descriptor.min), analysis::Response::MIN_HZ);
        assert_eq!(f64::from(descriptor.max), analysis::Response::MAX_HZ);
        assert!(matches!(descriptor.taper, Taper::Log));
    }
    assert!((response.cutoff_x() - 0.44).abs() < 1e-5);
    let layout = filter::handle_layout(&response);
    assert!((layout.x - 0.44).abs() < 1e-5);
    assert!((layout.resonance - 0.63).abs() < 1e-6);
    assert!((analysis::Response::frequency_x(20.) - 0.).abs() < 1e-6);
    assert!((analysis::Response::frequency_x(20_000.) - 1.).abs() < 1e-6);
    assert!((analysis::Response::frequency_x(1.) - 0.).abs() < 1e-6);

    let keys = filter::FilterKeys::for_filter(2).unwrap();
    assert_eq!(keys.cutoff, "filter2.cutoff");
    assert_eq!(keys.resonance, "filter2.resonance");
    assert_eq!(
        keys.accessibility_caption(),
        "cutoff frequency and resonance"
    );
    assert!(filter::FilterKeys::for_filter(0).is_none());
    assert!(filter::FilterDrag::begin(&d, 1).is_some());
    assert!(
        filter::FilterDrag::begin(&d, 2).is_none(),
        "filter2 defaults off, so its flat response has no direct handle"
    );
    d.set("filter1.mode", json!("off")).unwrap();
    assert!(filter::FilterDrag::begin(&d, 1).is_none());
}

#[test]
fn filter_drag_applies_cutoff_and_resonance_in_one_revision_and_clamps() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let cutoff = V1::get("filter1.cutoff").unwrap();
    let baseline_x = cutoff.normalize(1000.).unwrap();
    let mut drag = filter::FilterDrag::begin(&d, 1).unwrap();
    let revision = d.edit_revision();

    assert!(drag.change(&mut d, 0.16, 0.5).unwrap());
    assert_eq!(d.edit_revision(), revision + 1);
    assert!(
        (d.value("filter1.cutoff").unwrap().as_f64().unwrap() - (baseline_x + 0.16)).abs() < 1e-9
    );
    assert!((d.plain("filter1.resonance").unwrap() - 0.5).abs() < 1e-6);
    assert_eq!(d.last_touched(), Some("filter1.cutoff"));

    assert!(drag.change(&mut d, 10., 10.).unwrap());
    assert_eq!(d.edit_revision(), revision + 2);
    assert_eq!(d.value("filter1.cutoff"), Some(json!(1.)));
    assert_eq!(d.value("filter1.resonance"), Some(json!(1.)));
}

#[test]
fn filter_drag_exact_reversal_restores_implicit_representation() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let opening = d.patch().clone();
    let revision = d.edit_revision();
    let mut drag = filter::FilterDrag::begin(&d, 1).unwrap();

    assert!(drag.change(&mut d, 0.16, 0.5).unwrap());
    assert!(drag.change(&mut d, 0., 0.).unwrap());
    assert_eq!(
        drag.commit(&mut d).unwrap(),
        control::ScalarGestureEnd::Commit { changed: false }
    );
    assert_ne!(d.edit_revision(), revision);
    assert_eq!(d.patch(), &opening);
    assert_eq!(d.last_touched(), None);
    assert!(d.patch()["set"].get("filter1.cutoff").is_none());
    assert!(d.patch()["set"].get("filter1.resonance").is_none());
}

#[test]
fn filter_drag_cancel_restores_both_scalars_without_unrelated_edits() {
    let patch = json!({"version":1,"set":{"filter1.cutoff":0.31,"filter1.resonance":0.63}});
    let mut d = Draft::new(target(), patch).unwrap();
    let mut drag = filter::FilterDrag::begin(&d, 1).unwrap();
    d.set_plain("osc1.pos", 0.4).unwrap();

    assert!(drag.change(&mut d, 0.2, -0.3).unwrap());
    assert_eq!(
        drag.cancel(&mut d).unwrap(),
        control::ScalarGestureEnd::Cancel { restored: true }
    );
    assert_eq!(d.patch()["set"]["filter1.cutoff"], json!(0.31));
    assert_eq!(d.patch()["set"]["filter1.resonance"], json!(0.63));
    assert_eq!(d.plain("osc1.pos"), Some(0.4));
    assert_eq!(d.last_touched(), Some("osc1.pos"));
}

#[test]
fn stale_filter_drag_fails_before_any_partial_mutation() {
    let mut d = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let mut drag = filter::FilterDrag::begin(&d, 1).unwrap();
    d.set_plain("filter1.resonance", 0.4).unwrap();
    let before = d.patch().clone();

    let error = drag.change(&mut d, 0.2, 0.3).unwrap_err();
    assert!(error.contains("Stale Forge filter drag control"));
    assert_eq!(d.patch(), &before);
}

#[test]
fn preset_browser_cursor_wraps_and_query_edits_reset_browsing() {
    let mut browser = browser::PresetBrowser::new();
    assert_eq!(browser.move_cursor(3, 1), Some(0));
    assert_eq!(browser.move_cursor(3, 1), Some(1));
    assert_eq!(browser.move_cursor(3, 1), Some(2));
    assert_eq!(browser.move_cursor(3, 1), Some(0));
    assert_eq!(browser.move_cursor(3, -1), Some(2));
    assert_eq!(browser.cursor(), Some(2));
    assert_eq!(
        browser.status(3, 10),
        browser::PresetBrowserStatus {
            match_count: 3,
            total_count: 10,
            cursor_position: Some(3),
        }
    );
    browser.set_query("wobble");
    assert_eq!(browser.cursor(), None);
    assert_eq!(browser.move_cursor(3, -1), Some(2));
    assert_eq!(browser.clear_query_to_selection(&[], ""), None);
    assert_eq!(browser.cursor(), None);
    assert_eq!(browser.move_cursor(0, 1), None);
}

#[test]
fn preset_browser_keyboard_preview_and_explicit_choice_use_canonical_selection() {
    let names = ["Wobble 1/8T", "Deep Diction", "Cloud Map"];
    let presets = names
        .into_iter()
        .map(|name| Preset::from_factory(rizz_dsp::forge::presets::find(name).unwrap()).unwrap())
        .collect::<Vec<_>>();
    let opening = json!({"version":1,"set":{"osc1.pos":0.2}});
    let mut draft = Draft::new(target(), opening.clone()).unwrap();
    let mut browser = browser::PresetBrowser::new();

    browser.set_query("cloud");
    assert_eq!(browser.matching_indices(&presets), vec![2]);
    let selected = browser
        .preview_key(&mut draft, &presets, browser::PresetBrowseKey::Submit)
        .unwrap()
        .unwrap();
    assert_eq!(selected.name, "Cloud Map");
    assert_eq!(draft.name(), "Cloud Map");
    assert!(draft.request().is_some_and(|request| request.replace));

    browser.set_query("wobble genre:dubstep");
    assert!(!browser.matching_indices(&presets).is_empty());
    let chosen = browser.choose(&mut draft, &presets[0]).unwrap();
    assert_eq!(chosen.name, "Wobble 1/8T");
    assert_eq!(browser.query(), "");
    assert_eq!(browser.cursor(), None);

    draft.cancel();
    assert_eq!(draft.patch(), &opening);
    assert!(draft.request().is_none());
}

#[test]
fn factory_browser_view_exposes_hierarchy_focus_geometry_and_session_status() {
    let presets = ["Wobble 1/8T", "Deep Diction", "Cloud Map"]
        .into_iter()
        .map(|name| Preset::from_factory(rizz_dsp::forge::presets::find(name).unwrap()).unwrap())
        .collect::<Vec<_>>();
    let opening: Value = serde_json::from_str(
        &rizz_dsp::forge::presets::find("Wobble 1/8T")
            .unwrap()
            .patch_json(),
    )
    .unwrap();
    let mut draft = Draft::new(target(), opening).unwrap();
    let mut browser = browser::PresetBrowser::new();
    assert_eq!(browser.move_cursor(3, 1), Some(0));

    let compact = browser::factory_browser_frame(300., 180.).unwrap();
    assert!(compact.compact);
    assert_eq!(
        compact.row_height,
        browser::FACTORY_BROWSER_COMPACT_ROW_HEIGHT
    );
    assert_eq!(
        compact.search_bounds.height,
        browser::FACTORY_BROWSER_SEARCH_HEIGHT
    );
    assert_eq!(
        compact.clear_bounds.height,
        browser::FACTORY_BROWSER_SEARCH_HEIGHT
    );
    assert_eq!(
        compact.search_bounds.right() + browser::FACTORY_BROWSER_SPACING,
        compact.clear_bounds.x
    );
    assert_eq!(compact.clear_bounds.right(), 300.);
    assert_eq!(compact.status_bounds.bottom(), 180.);
    let expanded = browser::factory_browser_frame(640., 360.).unwrap();
    assert!(!expanded.compact);
    assert_eq!(expanded.row_height, browser::FACTORY_BROWSER_ROW_HEIGHT);
    assert!(browser::factory_browser_frame(239., 180.).is_err());
    assert!(browser::factory_browser_frame(300., 95.).is_err());

    let view = browser::factory_browser_view(&browser, &presets, &draft, compact);
    assert_eq!(view.rows.len(), 3);
    assert_eq!(view.rows[0].focus_order, 2);
    assert_eq!(view.rows[0].match_index, 0);
    assert!(view.rows[0].selected);
    assert!(view.rows[0].cursor);
    assert!(view.rows[0].factory);
    assert!(view.rows[0].metadata_summary.is_some());
    assert!(view.rows[0].hierarchy.contains(" / Wobble 1/8T"));
    assert!(
        view.rows[0]
            .accessibility_help
            .contains("Replace the local draft")
    );
    assert_eq!(view.rows[1].focus_order, 3);
    assert_eq!(view.clear.label, "Clear");
    assert!(!view.clear.enabled);
    assert_eq!(view.clear.restore_match_index, Some(0));
    assert_eq!(view.clear.focus_order, 1);
    assert_eq!(view.clear.bounds, compact.clear_bounds);
    assert!(view.clear.accessibility_help.contains("current sound"));
    assert!(!view.rows[1].selected);
    assert!(!view.groups.is_empty());
    assert!(view.groups.iter().all(|group| group.row_count > 0));
    assert!(view.list_content_height > compact.list_bounds.height);
    assert_eq!(view.status_text, "1 of 3 · 3 total");
    assert!(view.status_accessibility.contains("3 matching presets"));

    let wobble = rizz_dsp::forge::presets::find("Wobble 1/8T").unwrap();
    assert_eq!(
        browser::factory_preset_metadata_summary("Wobble 1/8T"),
        Some(format!(
            "{} · {} · {}",
            wobble.bank, wobble.genre, wobble.character
        ))
    );
    assert_eq!(
        browser::scoped_factory_metadata_query("bank", wobble.bank),
        format!("bank:\"{}\"", wobble.bank)
    );

    let status = browser::factory_session_status(&draft);
    assert_eq!(
        status.factory_modification,
        crate::forge::FactoryModification::Unmodified
    );
    assert_eq!(status.edit_state, crate::forge::ForgeEditState::SavedPatch);
    assert_eq!(status.compact_text, "Wobble 1/8T · Factory · Saved patch");
    assert_eq!(
        status.accessibility_text,
        "Wobble 1/8T · factory unmodified · saved patch"
    );

    draft.set_plain("osc1.pos", 0.625).unwrap();
    let status = browser::factory_session_status(&draft);
    assert_eq!(
        status.factory_modification,
        crate::forge::FactoryModification::Modified
    );
    assert_eq!(
        status.edit_state,
        crate::forge::ForgeEditState::LocalChanges
    );
    assert_eq!(
        status.compact_text,
        "Wobble 1/8T · Modified · Local changes"
    );
}

#[test]
fn custom_preset_capture_validates_names_conflicts_patch_and_mappings() {
    let mut draft = Draft::new(
        target(),
        json!({"version":1,"preset":"Wobble 1/8T","set":{"osc1.pos":0.25},"route":[]}),
    )
    .unwrap();
    draft.set_plain("osc1.pos", 0.625).unwrap();
    let factory =
        Preset::from_factory(rizz_dsp::forge::presets::find("Wobble 1/8T").unwrap()).unwrap();
    let mappings = vec![
        super::Mapping {
            label: "Vowel/Table".into(),
            key: "osc1.pos".into(),
        },
        super::Mapping {
            label: "Grit".into(),
            key: "filter1.drive".into(),
        },
    ];
    let library = vec![factory];
    let before = draft.patch().clone();

    let custom =
        browser::custom_preset_from_draft("  My Bass  ", &draft, &mappings, &library).unwrap();
    assert_eq!(custom.name, "My Bass");
    assert_eq!(custom.patch["preset"], json!("My Bass"));
    assert_eq!(custom.patch["set"]["osc1.pos"], before["set"]["osc1.pos"]);
    assert_eq!(custom.mappings, mappings);
    assert_eq!(draft.patch(), &before);

    assert!(
        browser::new_custom_preset_name("wobble 1/8t", &library)
            .unwrap_err()
            .contains("factory")
    );
    let mut library = library;
    library.push(custom);
    assert!(
        browser::new_custom_preset_name("my bass", &library)
            .unwrap_err()
            .contains("already exists")
    );
    for invalid in ["", "   ", "line\nbreak", &"x".repeat(65)] {
        assert!(browser::new_custom_preset_name(invalid, &library).is_err());
    }
}

#[test]
fn preset_browser_submit_establishes_cursor_for_the_next_keyboard_step() {
    let presets = ["Wobble 1/8T", "Deep Diction", "Cloud Map"]
        .into_iter()
        .map(|name| Preset::from_factory(rizz_dsp::forge::presets::find(name).unwrap()).unwrap())
        .collect::<Vec<_>>();
    let mut draft = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let mut browser = browser::PresetBrowser::new();

    browser
        .preview_key(&mut draft, &presets, browser::PresetBrowseKey::Submit)
        .unwrap();
    assert_eq!(browser.cursor(), Some(0));
    browser.preview_move(&mut draft, &presets, 1).unwrap();
    assert_eq!(draft.name(), "Deep Diction");
    assert_eq!(browser.cursor(), Some(1));
}

#[test]
fn failed_preset_choice_preserves_browser_query_and_cursor() {
    let mut draft = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
    let mut browser = browser::PresetBrowser::new();
    browser.set_query("broken");
    browser.move_cursor(2, 1);
    let invalid = Preset {
        name: "Broken".into(),
        patch: json!({"version":2,"set":{}}),
        mappings: Vec::new(),
    };
    assert!(browser.choose(&mut draft, &invalid).is_err());
    assert_eq!(browser.query(), "broken");
    assert_eq!(browser.cursor(), Some(0));
    assert_eq!(draft.patch(), &json!({"version":1,"set":{}}));

    let valid = Preset {
        name: "Broken".into(),
        patch: json!({"version":1,"set":{}}),
        mappings: Vec::new(),
    };
    assert!(
        browser
            .choose_match_named(&mut draft, std::slice::from_ref(&valid), 1, "Broken")
            .is_err()
    );
    assert_eq!(browser.query(), "broken");
    assert_eq!(draft.patch(), &json!({"version":1,"set":{}}));
}

#[test]
fn scoped_browser_clear_restores_selection_and_named_activation_rejects_stale_rows() {
    let presets = ["Wobble 1/8T", "Deep Diction", "Cloud Map"]
        .into_iter()
        .map(|name| Preset::from_factory(rizz_dsp::forge::presets::find(name).unwrap()).unwrap())
        .collect::<Vec<_>>();
    let cloud = rizz_dsp::forge::presets::find("Cloud Map").unwrap();
    let mut draft =
        Draft::new(target(), serde_json::from_str(&cloud.patch_json()).unwrap()).unwrap();
    let opening = draft.patch().clone();
    let mut browser = browser::PresetBrowser::new();

    browser.set_query("deep");
    assert_eq!(browser.matching_indices(&presets), vec![1]);
    assert_eq!(
        browser.clear_query_to_selection(&presets, draft.name()),
        Some(2)
    );
    assert_eq!(browser.query(), "");
    assert_eq!(browser.cursor(), Some(2));
    assert_eq!(draft.patch(), &opening);

    browser.set_query("cloud");
    assert_eq!(
        browser.restore_cursor_to_selection(&presets, draft.name()),
        Some(0)
    );
    assert_eq!(browser.query(), "cloud");

    browser.set_query("deep");
    assert!(
        browser
            .choose_match_named(&mut draft, &presets, 0, "Cloud Map")
            .is_err()
    );
    assert_eq!(browser.query(), "deep");
    assert_eq!(draft.patch(), &opening);

    browser.set_query("cloud");
    assert!(
        browser
            .choose_match_named(&mut draft, &presets, 0, "Deep Diction")
            .is_err()
    );
    assert_eq!(browser.query(), "cloud");
    assert_eq!(draft.patch(), &opening);

    let chosen = browser
        .choose_match_named(&mut draft, &presets, 0, "Cloud Map")
        .unwrap();
    assert_eq!(chosen.name, "Cloud Map");
    assert_eq!(browser.query(), "");
    assert_eq!(browser.cursor(), None);
    assert_eq!(draft.name(), "Cloud Map");
}

#[test]
fn peak_indicator_vectors_cover_measurement_hold_reset_overrange_and_unavailable_states() {
    vectors::validate_peak_indicator_vectors().unwrap();
}

#[test]
fn lfo_section_vectors_cover_rate_origin_preview_inactive_states_and_resize() {
    let report = vectors::validate_lfo_section_vectors(target()).unwrap();
    assert!(report.compact.frame.compact);
    assert!(!report.expanded.frame.compact);
    assert_eq!(report.compact.frame.required_height, 434.);
    assert_eq!(report.expanded.frame.required_height, 328.);
    assert!(report.narrow_width_rejected);
    assert!(report.short_height_rejected);
    assert_eq!(report.focus_order, (1..=12).collect::<Vec<_>>());
    assert_eq!(report.focus_keys[0], "lfo1.shape");
    assert_eq!(report.focus_keys[1], "lfo1.sync");
    assert_eq!(report.focus_keys[2], "lfo1.origin");
    assert_eq!(report.focus_keys[11], "lfo1.count");
    assert_eq!(report.default_rate_label, "1/4");
    assert_eq!(report.default_division_label.as_deref(), Some("1/4"));
    assert!(!report.default_origin_free_enabled);
    assert!(report.default_origin_note_enabled);
    assert!(report.free_rate_enabled_after_free_sync);
    assert!(report.free_origin_enabled_after_free_sync);
    assert!(report.division_disabled_while_origin_free);
    assert_eq!(report.free_rate_text, "2.00 Hz");
    assert_eq!(report.triplet_division_label.as_deref(), Some("1/8T"));
    assert_eq!(report.typed_min_phase_normalized, 0.);
    assert_eq!(report.typed_max_phase_normalized, 1.);
    assert!((report.fine_phase_delta - 0.001).abs() < 1e-12);
    assert!(report.width_enabled_for_pulse);
    assert!(report.width_disabled_for_square);
    assert!(report.count_enabled_for_steps);
    assert!(report.count_disabled_for_sine);
    assert!(report.global_on_disabled_for_note_origin);
    assert_eq!(
        report.pattern_preview_kind,
        super::lfo::LfoPreviewKind::RatePattern
    );
    assert_eq!(report.pattern_step_count, 3);
    assert_eq!(report.pattern_total_ticks, 3200);
    assert!(report.waveform_hidden_for_pattern);
    assert!(report.sync_free_disabled_with_pattern);
    assert!(report.preview_matches_canonical_analysis);
    assert!(report.gate_matches_canonical_analysis);
    assert!(report.phase_cancel_restored_opening_patch);
    assert_eq!(report.independent_rate_labels, ["2.00 Hz", "4.00 Hz"]);
    assert!(report.compact_hit_geometry_valid);
    assert!(report.expanded_hit_geometry_valid);
}

#[test]
fn env1_adsr_section_vectors_cover_tapers_entry_precision_feedback_and_resize() {
    let report = vectors::validate_envelope_adsr_vectors(target()).unwrap();
    assert!(report.compact.frame.compact);
    assert!(!report.expanded.frame.compact);
    assert_eq!(report.compact.frame.required_height, 390.);
    assert_eq!(report.expanded.frame.required_height, 454.);
    assert!(report.narrow_width_rejected);
    assert!(report.short_height_rejected);
    assert_eq!(report.focus_order, [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(report.focus_keys[0], "env1.attack");
    assert_eq!(report.focus_keys[7], "env1.retrigger");
    assert_eq!(report.typed_attack_normalized, 0.025);
    assert!((report.fine_attack_delta - 0.001).abs() < 1e-12);
    assert!(report.sustain_cancel_restored_opening_patch);
    assert_eq!(report.retrigger_mode, "legato");
    assert!(report.retrigger_feedback.contains("continue attack"));
    assert!(report.sustain_feedback.contains("held while gated"));
    assert_eq!(report.preview_sample_count, 192);
    assert!(report.preview_peak >= 0.95);
    assert_eq!(
        report.compact.adsr_controls[0].accessibility_label,
        "Attack Envelope 1"
    );
    assert!(
        report.compact.accessibility_status.contains("attack")
            && report.compact.accessibility_status.contains("sustain")
    );
}

#[test]
fn voice_section_vectors_cover_enabled_states_entry_reset_cancellation_and_routes() {
    let report = vectors::validate_voice_section_vectors(target()).unwrap();
    assert!(report.compact.frame.compact);
    assert!(!report.expanded.frame.compact);
    assert!(report.narrow_width_rejected);
    assert!(report.short_height_rejected);
    assert_eq!(report.focus_order, vec![1, 2, 3, 4, 5, 6]);
    assert_eq!(
        report.focus_keys,
        [
            "mode",
            "polyphony",
            "routing",
            "glide.time",
            "glide.trigger",
            "glide.type"
        ]
    );
    assert_eq!(report.default_status, "Poly · up to 32 voices · glide off");
    assert!(report.default_polyphony_enabled);
    assert!(report.glide_controls_inactive_at_zero);
    assert!(!report.mono_polyphony_enabled);
    assert!(!report.legato_polyphony_enabled);
    assert!(report.glide_controls_enabled_at_nonzero);
    assert!(report.modulated_zero_glide_controls_enabled);
    assert!(report.negative_only_glide_modulation_stays_inactive);
    assert!(
        report
            .modulated_zero_glide_status
            .contains("modulated glide")
    );
    assert_eq!(report.typed_glide_normalized, 0.125);
    assert!((report.integer_keyboard_step - 1. / 31.).abs() < 1e-12);
    assert_eq!(report.reset_glide_normalized, 0.);
    assert!(report.glide_cancel_restored_opening_patch);
    assert_eq!(
        report.bass_to_lead_changed_keys,
        [
            "filter1.cutoff",
            "glide.time",
            "glide.trigger",
            "glide.type",
            "mode",
            "polyphony"
        ]
    );
    assert!(report.unrelated_routes_preserved);
    assert!(report.unrelated_sound_state_preserved);
    assert!(report.compact_hit_geometry_valid);
    assert!(report.expanded_hit_geometry_valid);
}

#[test]
fn oscillator_section_vectors_cover_source_frame_independence_reset_and_resize() {
    let report = vectors::validate_oscillator_section_vectors(target()).unwrap();
    assert!(report.compact.frame.compact);
    assert!(!report.expanded.frame.compact);
    assert_eq!(report.compact.frame.required_height, 506.);
    assert_eq!(report.expanded.frame.required_height, 416.);
    assert!(report.narrow_width_rejected);
    assert!(report.short_height_rejected);
    assert_eq!(report.focus_order, (1..=11).collect::<Vec<_>>());
    assert_eq!(report.focus_keys[0], "osc1.table");
    assert_eq!(report.focus_keys[1], "osc1.warp.mode");
    assert_eq!(report.focus_keys[2], "osc1.pos");
    assert_eq!(report.focus_keys[10], "osc1.random");
    assert_eq!(
        report.default_status,
        "Basic · pos 0.000 · level 0.500 · unison 1"
    );
    assert_eq!(report.default_osc1_level, "0.500");
    assert_eq!(report.default_osc2_level, "0.000");
    assert_eq!(report.typed_min_position_normalized, 0.);
    assert_eq!(report.typed_max_position_normalized, 1.);
    assert!((report.fine_position_delta - 0.001).abs() < 1e-12);
    assert_eq!(report.typed_min_detune_normalized, 0.);
    assert_eq!(report.typed_max_detune_normalized, 1.);
    assert_eq!(report.typed_min_curve_normalized, 0.);
    assert_eq!(report.typed_max_curve_normalized, 1.);
    assert_eq!(report.typed_max_unison_wire, json!(16));
    assert!((report.independent_positions[0] - 0.75).abs() < 1e-12);
    assert!((report.independent_positions[1] - 0.25).abs() < 1e-12);
    assert!((report.independent_levels[0] - 0.8).abs() < 1e-12);
    assert!((report.independent_levels[1] - 0.2).abs() < 1e-12);
    assert!(report.active_frames_follow_independent_positions);
    assert!(report.preview_matches_canonical_analysis);
    assert_eq!(report.preview_sample_count, 2048);
    assert_eq!(report.preview_frame_count, 9);
    assert!(report.position_cancel_restored_opening_patch);
    assert_eq!(report.reset_position_normalized, 0.);
    assert!((report.reset_detune_normalized - 0.1).abs() < 1e-12);
    assert_eq!(report.reset_detune_text, "10.00 cents");
    assert_eq!(report.reset_preserved_table, "Felt Tooth");
    assert_eq!(report.reset_preserved_warp_mode, "bend");
    assert!((report.reset_preserved_curve_normalized - 0.75).abs() < 1e-12);
    assert!(report.pitch_feedback.contains("detune 25.00 cents"));
    assert!(report.pitch_feedback.contains("curve 2.000 r"));
    assert!((report.pitch_curve_normalized - 0.75).abs() < 1e-12);
    assert!(report.stale_frame_bank_rejected);
}

#[test]
fn filter_response_section_vectors_cover_endpoints_peak_feedback_reset_and_resize() {
    let report = vectors::validate_filter_response_vectors(target()).unwrap();
    assert!(report.compact.frame.compact);
    assert!(!report.expanded.frame.compact);
    assert_eq!(report.compact.frame.required_height, 408.);
    assert_eq!(report.expanded.frame.required_height, 422.);
    assert!(report.narrow_width_rejected);
    assert!(report.short_height_rejected);
    assert_eq!(report.focus_order, [1, 2, 3, 4, 5]);
    assert_eq!(
        report.focus_keys,
        [
            "filter1.cutoff",
            "filter1.resonance",
            "filter1.mode",
            "filter1.cascade",
            "filter1.negative"
        ]
    );
    assert_eq!(report.typed_min_cutoff_normalized, 0.);
    assert_eq!(report.typed_max_cutoff_normalized, 1.);
    assert_eq!(report.min_cutoff_x, 0.);
    assert_eq!(report.max_cutoff_x, 1.);
    assert!((report.fine_cutoff_delta - 0.001).abs() < 1e-12);
    assert_eq!(report.typed_max_resonance_normalized, 1.);
    assert_eq!(report.max_resonance_handle, 1.);
    assert!(report.resonance_cancel_restored_opening_patch);
    assert!(report.off_preview_flat);
    assert!(!report.off_direct_manipulation_enabled);
    assert!(report.stock_resonance_peak_db > 2.8);
    assert!(report.cascade_peak_db > report.stock_resonance_peak_db * 1.9);
    assert!(report.extreme_peak_db > 36.);
    assert!(report.extreme_positive_peak_clamped);
    assert!(
        report
            .extreme_feedback
            .contains("display clamps above +36 dB")
    );
    assert!(report.preview_matches_canonical_analysis);
    assert_eq!(report.preview_sample_count, 128);
    assert_eq!(report.reset_cutoff_text, "1.000 kHz");
    assert_eq!(report.reset_resonance_normalized, 0.);
    assert_eq!(report.reset_preserved_mode, "low");
    assert!(report.reset_preserved_cascade);
    assert_eq!(report.compact.cutoff.accessibility_label, "Cutoff Filter 1");
    assert!(
        report
            .compact
            .accessibility_status
            .contains("Small-signal response peak")
    );
}

#[test]
fn matrix_section_vectors_cover_routes_depth_removal_full_invalid_and_cancel() {
    let report = vectors::validate_matrix_section_vectors(target()).unwrap();
    assert!(report.compact.frame.compact);
    assert!(!report.expanded.frame.compact);
    assert_eq!(report.compact.frame.required_height, 244.);
    assert_eq!(report.expanded.frame.required_height, 188.);
    assert!(report.narrow_width_rejected);
    assert!(report.short_height_rejected);
    assert_eq!(report.default_add_slot, 1);
    assert_eq!(report.source_choice_count, 22);
    assert_eq!(report.via_choice_count, 23);
    assert_eq!(report.destination_choice_count, 7);
    assert_eq!(
        report.exact_edit_values,
        ["lfo2", "macro1", "osc1.pos", "-0.250"]
    );
    assert!((report.negative_depth_normalized - 0.375).abs() < 1e-12);
    assert!(report.removal_cleared_route_and_override);
    assert!(report.cancel_restored_opening_patch);
    assert!(report.depth_cancel_restored_implicit_representation);
    assert_eq!(report.depth_cancel_restored_readout, "0.320");
    assert_eq!(report.full_matrix_rows, 16);
    assert!(report.full_matrix_full);
    assert!(report.full_matrix_add_hidden);
    assert_eq!(
        report.full_matrix_status,
        "16 of 16 modulation routes · matrix full"
    );
    assert_eq!(report.full_matrix_last_remove_focus_order, 80);
    assert_eq!(report.full_matrix_add_after_removal_slot, Some(16));
    assert!(report.invalid_source_rejected);
    assert!(report.invalid_via_rejected);
    assert!(report.invalid_destination_rejected);
    assert!(report.invalid_depth_rejected);
    assert!(report.invalid_slot_rejected);
    assert!(report.duplicate_slots_rejected);
    assert!(report.invalid_input_preserved_patch);
    assert!(report.compact_hit_geometry_valid);
    assert!(report.expanded_hit_geometry_valid);
    assert_eq!(report.compact_focus_orders, [1, 2, 3, 4, 5]);
}
