use super::*;
use crate::vm::forge::{Preset, Target, peak::OutputLevelMeasurement};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use rizz_core::{DeviceId, TrackId};
use rizz_dsp::forge::params;

#[test]
fn forge_editor_pages_1280x720() {
    use crate::vm::forge::analysis::Frames;
    use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
    use rizz_dsp::forge::recipes;
    let Some(path) = std::env::var_os("RIZZ_FORGE_CAPTURE") else {
        return;
    };
    let folder = std::path::PathBuf::from(path);
    assert!(folder.is_absolute());
    std::fs::create_dir(&folder).expect("choose a fresh capture directory");
    let mut editor = Editor::default();
    let draft = fixture();
    let maps = mappings();
    let presets = bank(&draft);
    let basic = recipes::find("Basic").unwrap();
    let first = Frames::build(basic);
    let waveform = first.samples(0.5);
    editor.sound.frames = [Some(first), None];
    let renderer = WgpuTestRenderer::from_render_state(create_render_state(
        default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    ));
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .renderer(renderer)
        .build_ui_state(
            move |ui,
                  (editor, draft, measurement): &mut (
                Editor,
                Draft,
                Option<OutputLevelMeasurement>,
            )| {
                editor.show_with_output_levels(
                    ui,
                    draft,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        mappings: &maps,
                    },
                    *measurement,
                );
            },
            (editor, draft, OutputLevelMeasurement::new(0.5, 0.25).ok()),
        );
    h.state_mut().2 = OutputLevelMeasurement::new(1.412_537_5, 0.25).ok();
    h.run_steps(2);
    h.state_mut().2 = OutputLevelMeasurement::new(0.25, 0.2).ok();
    h.run_steps(4);
    let frame = h.render().expect("Forge over-range peak snapshot");
    frame
        .save(folder.join("instrument-peak-over-1280x720.png"))
        .unwrap();
    h.get_by_label("Reset held measured output peak").click();
    h.run_steps(4);
    let frame = h.render().expect("Forge reset peak snapshot");
    frame
        .save(folder.join("instrument-peak-reset-1280x720.png"))
        .unwrap();
    h.state_mut().2 = None;
    h.run_steps(4);
    let frame = h.render().expect("Forge unavailable peak snapshot");
    frame
        .save(folder.join("instrument-peak-unavailable-1280x720.png"))
        .unwrap();
    h.state_mut().2 = OutputLevelMeasurement::new(0.5, 0.25).ok();
    h.run_steps(4);
    for (page, file) in [
        (Page::Instrument, "instrument"),
        (Page::Playable, "playable"),
        (Page::Oscillators, "oscillators"),
        (Page::Filter, "filter"),
        (Page::Mod, "mod"),
    ] {
        if page == Page::Oscillators {
            let second = &recipes::ALL[4];
            h.state_mut()
                .1
                .set("osc2.table", json!(second.name))
                .unwrap();
            h.state_mut().1.set_plain("osc2.pos", 0.625).unwrap();
            h.state_mut().1.set("filter2.mode", json!("high")).unwrap();
            h.state_mut().1.set_plain("filter2.cutoff", 125.).unwrap();
            h.state_mut().0.sound.frames[1] = Some(Frames::build(second));
        }
        if page == Page::Mod {
            let steps: Vec<_> = [("1/2", "1/4"), ("1/4", "hold"), ("1/8T", "1/16")]
                .iter()
                .map(|(length, rate)| json!({"length":length,"rate":rate}))
                .collect();
            h.state_mut()
                .1
                .pattern(
                    "lfo1.pattern",
                    Some(json!({"mode":"continuous","steps":steps})),
                )
                .unwrap();
            h.state_mut().1.set_plain("lfo1.delay", 0.5).unwrap();
            h.state_mut().1.set_plain("lfo1.fade", 0.75).unwrap();
        }
        h.state_mut().0.page = page;
        h.event(egui::Event::PointerGone);
        h.run_steps(12);
        let frame = h.render().expect("Forge editor snapshot");
        assert_eq!(frame.dimensions(), (1280, 720));
        frame
            .save(folder.join(format!("{file}-1280x720.png")))
            .unwrap();
    }
    h.state_mut().0.page = Page::Instrument;
    h.run_steps(4);
    h.get_by_label("Choose preset").click();
    h.run_steps(8);
    let frame = h.render().expect("Forge preset browser snapshot");
    assert_eq!(frame.dimensions(), (1280, 720));
    frame
        .save(folder.join("instrument-browser-open-1280x720.png"))
        .unwrap();
}

fn fixture() -> Draft {
    Draft::new(Target{track:TrackId::new(),slot:DeviceId::new(),revision:14},json!({"version":1,"preset":"Wobble 1/8T","set":{
        "osc1.table":"Basic","osc1.pos":0.5,"osc1.level":0.45,"filter1.mode":"low","filter1.cutoff":0.534,"filter1.resonance":0.35,
        "lfo1.global":true,"lfo1.origin":"transport","lfo1.shape":"sine","lfo1.sync":"1/8T","lfo1.bipolar":true},
        "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.32}]})).unwrap()
}

fn factory_draft(name: &str) -> Draft {
    let factory = rizz_dsp::forge::presets::find(name).unwrap();
    Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        serde_json::from_str(&factory.patch_json()).unwrap(),
    )
    .unwrap()
}

fn mappings() -> Vec<Mapping> {
    [
        ("Wobble Rate", "lfo1.sync"),
        ("Wobble Depth", "matrix.1.depth"),
        ("Grit", "filter1.drive"),
        ("Vowel/Table", "osc1.pos"),
    ]
    .into_iter()
    .map(|(label, key)| Mapping {
        label: label.into(),
        key: key.into(),
    })
    .collect()
}

fn peak_harness(width: f32) -> Harness<'static, (Editor, Draft, Option<OutputLevelMeasurement>)> {
    Harness::builder()
        .with_size(vec2(width, 1400.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (editor, draft, measurement): &mut (Editor, Draft, Option<OutputLevelMeasurement>)| {
                let maps = mappings();
                editor.show_with_output_levels(
                    ui,
                    draft,
                    Inputs {
                        mappings: &maps,
                        ..Inputs::default()
                    },
                    *measurement,
                );
            },
            (Editor::default(), fixture(), None),
        )
}

#[test]
fn peak_indicator_unavailable_state_is_accessible_and_reset_disabled() {
    let mut h = peak_harness(1280.);
    h.run_steps(3);
    let indicator = h.get_by_label("Measured output peak indicator, measurement unavailable");
    let help = indicator.accesskit_node().description().unwrap();
    assert!(help.contains("host is not supplying output levels"));
    assert!(help.contains("No patch inference is substituted"));
    let reset = h.get_by_label("Reset held measured output peak");
    assert!(reset.accesskit_node().is_disabled());
}

#[test]
fn peak_indicator_measured_hold_over_reset_and_full_scale_are_read_only() {
    let mut h = peak_harness(1280.);
    h.state_mut().2 = OutputLevelMeasurement::new(0.5, 0.25).ok();
    h.run_steps(3);
    let indicator = h.get_by_label("Measured output peak indicator, within full scale");
    assert!(
        indicator
            .accesskit_node()
            .description()
            .unwrap()
            .contains("held peak -6.0 dBFS")
    );

    h.state_mut().2 = OutputLevelMeasurement::new(1.412_537_5, 0.25).ok();
    h.run_steps(2);
    h.state_mut().2 = OutputLevelMeasurement::new(0.25, 0.2).ok();
    h.run_steps(3);
    let indicator = h.get_by_label("Measured output peak indicator, over full scale");
    let help = indicator.accesskit_node().description().unwrap();
    assert!(help.contains("Current left -12.0 dBFS"));
    assert!(help.contains("held peak +3.0 dBFS"));
    assert!(help.contains("does not alter audio"));

    h.get_by_label("Reset held measured output peak").focus();
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    h.get_by_label("Measured output peak indicator, within full scale");

    h.state_mut().2 = OutputLevelMeasurement::new(1., 1.).ok();
    h.run_steps(3);
    h.get_by_label("Measured output peak indicator, at full scale");
    assert!(h.state().1.patch()["set"].get("output").is_none());
}

#[test]
fn peak_indicator_continues_host_measurement_history_while_page_is_hidden() {
    let mut h = peak_harness(1280.);
    h.state_mut().0.page = Page::Playable;
    h.state_mut().2 = OutputLevelMeasurement::new(1.412_537_5, 0.25).ok();
    h.run_steps(2);
    h.state_mut().2 = OutputLevelMeasurement::new(0.25, 0.2).ok();
    h.run_steps(2);
    h.state_mut().0.page = Page::Instrument;
    h.run_steps(3);
    h.get_by_label("Measured output peak indicator, over full scale");
}

#[test]
fn peak_indicator_compact_width_keeps_reset_accessible() {
    let mut h = peak_harness(360.);
    h.state_mut().2 = OutputLevelMeasurement::new(0.5, 0.25).ok();
    h.run_steps(3);
    h.get_by_label("Measured output peak indicator, within full scale");
    let reset = h.get_by_label("Reset held measured output peak");
    assert!(!reset.accesskit_node().is_disabled());
}

#[test]
fn patterned_rate_retains_registry_help_and_warns_before_replacement() {
    let mut d = fixture();
    d.pattern(
        "lfo1.pattern",
        Some(json!({"steps":[{"length":"1/4","rate":"1/8"}]})),
    )
    .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1040., 644.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        mappings: &mappings(),
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), d),
        );
    h.run_steps(3);
    let help = h
        .get_by_label("Wobble Rate · lfo1.sync")
        .accesskit_node()
        .description()
        .unwrap();
    assert!(help.contains(V1::get("lfo1.sync").unwrap().help));
    assert!(help.contains("clears the current rate pattern"));
    assert!(h.state().1.patch()["set"]["lfo1.pattern"].is_object());
}

#[test]
fn rate_pattern_start_uses_shared_defaults() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                d,
            ),
        );
    h.run_steps(3);
    h.get_by_label("lfo1.pattern · Rate pattern · 0 steps")
        .click();
    h.run_steps(4);
    h.get_by_label("lfo1.pattern · Start pattern").click();
    h.run_steps(3);
    let pattern = &h.state().1.patch()["set"]["lfo1.pattern"];
    assert!(pattern.get("mode").is_none());
    assert_eq!(
        pattern["steps"],
        json!([
            {"length":"1/2","rate":"1/4"},
            {"length":"1/2","rate":"1/8"},
            {"length":"1/2","rate":"1/8T"},
            {"length":"1/2","rate":"1/16"}
        ])
    );
}

#[test]
fn keyboard_distinguishes_pattern_steps_and_matrix_slots() {
    let mut d = fixture();
    d.pattern(
        "lfo1.pattern",
        Some(json!({"steps":[
            {"length":"1/2","rate":"1/4"},{"length":"1/4","rate":"1/8T"}
        ]})),
    )
    .unwrap();
    d.route(
        8,
        Some(json!({"slot":8,"source":"macro8","dest":"osc2.pos","depth":0.2})),
    )
    .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                d,
            ),
        );
    h.run_steps(3);
    let header = "lfo1.pattern · Rate pattern · 2 steps";
    h.get_by_label(header).focus();
    h.run_steps(2);
    assert!(h.get_by_label(header).is_focused(), "{header}");
    h.key_press(egui::Key::Enter);
    h.run_steps(16);
    for owner in ["lfo1.pattern · Step 1", "lfo1.pattern · Step 2"] {
        for field in ["Length", "Rate", "Remove"] {
            let label = format!("{owner} · {field}");
            let node = h.get_by_label(&label);
            assert!(
                node.accesskit_node()
                    .description()
                    .unwrap()
                    .contains(V1::get("lfo1.sync").unwrap().help)
            );
        }
    }
    for (slot, key) in [(1, "filter1.cutoff"), (8, "osc2.pos")] {
        for field in ["Source", "Via", "Destination", "Remove route"] {
            let label = format!("Matrix slot {slot} · {field}");
            let help = h
                .get_by_label(&label)
                .accesskit_node()
                .description()
                .unwrap();
            let depth = format!("matrix.{slot}.depth");
            let descriptor = V1::get(if field == "Destination" { key } else { &depth }).unwrap();
            assert!(help.contains(descriptor.help), "{label}");
        }
    }
    // Enter the traversal at the first row, then use only Tab and Enter.
    for (start, target) in [
        (
            "lfo1.pattern · Step 1 · Length",
            "lfo1.pattern · Step 2 · Remove",
        ),
        ("Matrix slot 1 · Source", "Matrix slot 8 · Remove route"),
    ] {
        h.get_by_label(start).focus();
        h.run_steps(2);
        assert!(h.get_by_label(start).is_focused(), "{start}");
        for _ in 0..20 {
            h.key_press(egui::Key::Tab);
            h.run_steps(2);
            if h.get_by_label(target).is_focused() {
                break;
            }
        }
        assert!(h.get_by_label(target).is_focused(), "{target}");
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
    }
    let draft = &h.state().1;
    assert_eq!(
        draft.patch()["set"]["lfo1.pattern"]["steps"],
        json!([{"length":"1/2","rate":"1/4"}])
    );
    assert_eq!(draft.routes().len(), 1);
    assert_eq!(draft.routes()[0]["slot"], 1);
}

#[test]
fn matrix_exact_choices_depth_and_removal_use_canonical_route_state() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                fixture(),
            ),
        );
    h.run_steps(4);

    h.get_by_label("Matrix slot 1 · Source").click();
    h.run_steps(3);
    h.get_by_label("lfo2").click();
    h.run_steps(3);
    assert_eq!(h.state().1.routes()[0]["source"], json!("lfo2"));

    h.get_by_label("Matrix slot 1 · Via").click();
    h.run_steps(3);
    h.get_by_label("env1").click();
    h.run_steps(3);
    assert_eq!(h.state().1.routes()[0]["via"], json!("env1"));

    h.get_by_label("Matrix slot 1 · Destination").click();
    h.run_steps(3);
    h.get_by_label("osc1.pos").click();
    h.run_steps(3);
    assert_eq!(h.state().1.routes()[0]["dest"], json!("osc1.pos"));

    let depth_before = h.state().1.plain("matrix.1.depth").unwrap();
    h.get_by_label("Depth · matrix.1.depth").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(h.state().1.plain("matrix.1.depth").unwrap() > depth_before);
    assert!(h.state().1.patch()["set"].get("matrix.1.depth").is_some());

    h.get_by_label("Matrix slot 1 · Remove route").click();
    h.run_steps(3);
    assert!(h.state().1.routes().is_empty());
    assert!(h.state().1.patch()["set"].get("matrix.1.depth").is_none());
    h.get_by_label("Matrix slot 1 · Add route").click();
    h.run_steps(3);
    assert_eq!(h.state().1.routes().len(), 1);
    assert_eq!(h.state().1.routes()[0]["slot"], json!(1));
    assert_eq!(h.state().1.routes()[0]["depth"], json!(0.));
}

#[test]
fn unlink_grit_keeps_patch_edits_on_apply() {
    let mut d = fixture();
    d.performance(&mappings()[2], 9.).unwrap();
    d.set_plain("macro1", 0.25).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1040., 644.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d, action): &mut (Editor, Draft, Option<Action>)| {
                if let Some(a) = e.show(ui, d, Inputs::default()) {
                    *action = Some(a);
                }
            },
            (Editor::default(), d, None),
        );
    h.run_steps(3);
    let unlink = "Unlink Grit from Shaper";
    h.get_by_label(unlink).focus();
    h.run_steps(2);
    assert!(h.get_by_label(unlink).is_focused(), "{unlink}");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().2.is_none());
    assert!(!h.state().1.shaper_requested());
    h.get_by_label("Apply").click();
    h.run_steps(3);
    let Some(Action::Apply(req)) = &h.state().2 else {
        panic!("expected Apply")
    };
    assert_eq!(req.grit, None);
    assert_eq!(req.body["set"]["filter1.drive"], 0.25);
    assert_eq!(req.body["set"]["macro1"], 0.25);
}

#[test]
fn narrow_editor_accessible_controls_and_cancel() {
    let mut d = fixture();
    let before = d.patch().clone();
    d.set_plain("filter1.cutoff", 300.).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(440., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d, action): &mut (Editor, Draft, Option<Action>)| {
                if let Some(a) = e.show(
                    ui,
                    d,
                    Inputs {
                        mappings: &mappings(),
                        ..Inputs::default()
                    },
                ) {
                    *action = Some(a);
                }
            },
            (Editor::default(), d, None),
        );
    h.run_steps(3);
    h.get_by_label("Wobble Depth · matrix.1.depth");
    h.get_by_label("Filter").click();
    h.run_steps(3);
    assert!(h.get_by_label("Cutoff · filter1.cutoff").rect().right() <= 440.);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(h.state().2, Some(Action::Cancel));
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn compact_cancel_restores_simple_scalar_edit() {
    let mut d = fixture();
    let before = d.patch().clone();
    d.set_plain("osc1.pos", 0.53).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(420., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d, action): &mut (Editor, Draft, Option<Action>)| {
                if let Some(a) = e.show(ui, d, Inputs::default()) {
                    *action = Some(a);
                }
            },
            (Editor::default().with_custom_preset_capture(true), d, None),
        );
    h.run_steps(3);
    for label in ["Custom preset name", "Save custom preset"] {
        let rect = h.get_by_label(label).rect();
        assert!(
            rect.left() >= 0. && rect.right() <= 420.,
            "{label} compact rect {rect:?}"
        );
    }
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(h.state().2, Some(Action::Cancel));
    assert_eq!(h.state().1.patch(), &before);
}

fn bank(d: &Draft) -> Vec<Preset> {
    (1..=128)
        .map(|n| {
            let name = if n == 1 {
                d.name().to_owned()
            } else {
                format!("Study {n:03}")
            };
            let mut patch = d.patch().clone();
            patch["preset"] = json!(name);
            Preset {
                name,
                patch,
                mappings: mappings(),
            }
        })
        .collect()
}

#[test]
fn full_bank_search_and_page_switches_keep_controls_reachable() {
    for width in [440., 1280.] {
        let mut draft = fixture();
        draft.set_plain("filter1.drive", 27.).unwrap();
        draft.set_plain("matrix.1.depth", -0.75).unwrap();
        let original = draft.patch().clone();
        let presets = bank(&draft);
        let maps = mappings();
        let mut h = Harness::builder()
            .with_size(vec2(width, 720.))
            .with_context_setup(theme::install)
            .build_ui_state(
                move |ui, (e, d): &mut (Editor, Draft)| {
                    e.show(
                        ui,
                        d,
                        Inputs {
                            presets: &presets,
                            mappings: &maps,
                            waveform: &[0., 1., -1., 0.],
                        },
                    );
                },
                (Editor::default(), draft),
            );
        h.run_steps(3);
        assert_eq!(h.state().1.patch(), &original);
        assert_eq!(h.state().1.request().unwrap().grit, None);
        for label in [
            "Grit · filter1.drive",
            "Vowel/Table · osc1.pos",
            "Macro 8 · macro8",
        ] {
            let rect = h.get_by_label(label).rect();
            assert!(rect.right() <= width, "{label}: {rect:?}");
            if width == 1280. {
                assert!(rect.left() < width, "{label}: {rect:?}");
            }
        }
        let macro_node = h.get_by_label("Macro 8 · macro8").accesskit_node();
        assert_eq!(macro_node.min_numeric_value(), Some(0.));
        assert_eq!(macro_node.max_numeric_value(), Some(1.));
        assert!((macro_node.numeric_value_step().unwrap() - 0.01).abs() < 1e-6);
        h.get_by_label("Find preset").click();
        h.run_steps(2);
        h.event(egui::Event::Text("study 128".into()));
        h.run_steps(2);
        h.get_by_label("Choose preset").click();
        h.run_steps(3);
        h.get_by_label("Study 128").click();
        h.run_steps(3);
        assert_eq!(h.state().1.name(), "Study 128");
        for page in ["Oscillators", "Filter", "Mod", "Instrument"] {
            h.get_by_label(page).click();
            h.run_steps(3);
            assert_eq!(h.state().1.patch()["set"], original["set"]);
            assert_eq!(h.state().1.request().unwrap().grit, None);
        }
    }
}

#[test]
fn instrument_overview_connects_oscillator_filter_envelope_and_keyboard() {
    let waveform = [0., 0.8, 0.2, -0.7, -0.1];
    let draft = fixture();
    let presets = bank(&draft);
    let mut h = Harness::builder()
        .with_size(vec2(1120., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    for label in [
        "Choose preset",
        "Wavetable · osc1.table",
        "Position · osc1.pos",
        "Cutoff · filter1.cutoff",
        "Attack · env1.attack",
        "Oscillator 1 waveform preview",
        "Filter 1 frequency response",
        "Envelope 1 preview",
    ] {
        h.get_by_label(label);
    }

    let position = "Position · osc1.pos";
    h.get_by_label(position).focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.51));

    let filter = h.state().0.sound.filters[0].as_ref().unwrap().1.clone();
    let envelope = h.state().0.sound.envelopes[0].as_ref().unwrap().1.clone();
    h.state_mut().1.set_plain("filter1.cutoff", 4000.).unwrap();
    h.state_mut().1.set_plain("env1.attack", 1.5).unwrap();
    h.run_steps(3);
    assert_ne!(h.state().0.sound.filters[0].as_ref().unwrap().1, filter);
    assert_ne!(h.state().0.sound.envelopes[0].as_ref().unwrap().1, envelope);
}

#[test]
fn instrument_overview_shows_scalar_destination_feedback() {
    let factory = rizz_dsp::forge::presets::find("Deep Diction").unwrap();
    let draft = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        serde_json::from_str(&factory.patch_json()).unwrap(),
    )
    .unwrap();
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(1120., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains("osc1.pos ← lfo1 depth 0.24")
            .count()
            > 0
    );
    assert!(
        h.query_all_by_label_contains("filter1.cutoff ← lfo1 depth 0.27")
            .count()
            > 0
    );
}

#[test]
fn instrument_page_shows_macro_routing_feedback() {
    let mut draft = fixture();
    draft
        .route(
            8,
            Some(json!({"slot":8,"source":"macro8","dest":"osc2.pos","depth":0.2})),
        )
        .unwrap();
    draft
        .route(
            9,
            Some(json!({"slot":9,"source":"lfo1","via":"macro8","dest":"filter1.cutoff","depth":0.27})),
        )
        .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1120., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains(
            "macro8 → osc2.pos depth 0.20, filter1.cutoff scaling lfo1 depth 0.27"
        )
        .count()
            > 0
    );
}

#[test]
fn mod_page_shows_live_source_destinations() {
    let factory = rizz_dsp::forge::presets::find("Deep Diction").unwrap();
    let draft = Draft::new(
        crate::vm::forge::Target {
            track: rizz_core::TrackId::new(),
            slot: rizz_core::DeviceId::new(),
            revision: 1,
        },
        serde_json::from_str(&factory.patch_json()).unwrap(),
    )
    .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1120., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                draft,
            ),
        );
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains("lfo1 → filter1.cutoff depth 0.27, osc1.pos depth 0.24")
            .count()
            > 0
    );
    assert_eq!(h.query_all_by_label("lfo1 waveform preview").count(), 1);
}

fn mod_harness(draft: Draft) -> Harness<'static, (Editor, Draft)> {
    Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                draft,
            ),
        )
}

#[test]
fn lfo_section_synced_division_shows_labels_preview_and_inactive_scalars() {
    let mut h = mod_harness(fixture());
    h.run_steps(4);
    assert_eq!(
        h.query_all_by_label_contains("sine · 1/8T · transport · On")
            .count(),
        1
    );
    assert_eq!(h.query_all_by_label("lfo1 waveform preview").count(), 1);
    assert!(
        h.query_all_by_label_contains("Free rate is inactive while a musical division is selected")
            .count()
            > 0
    );
    for label in [
        "Free rate · lfo1.rate",
        "Width · lfo1.width",
        "Step count · lfo1.count",
    ] {
        assert!(
            h.get_by_label(label).accesskit_node().is_disabled(),
            "{label} should be disabled in synced sine state"
        );
    }
    assert!(
        !h.get_by_label("Phase · lfo1.phase")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn lfo_section_free_rate_and_free_origin_are_active_when_canonically_compatible() {
    let mut draft = fixture();
    draft.set("lfo1.global", json!(false)).unwrap();
    draft.set("lfo1.sync", json!("free")).unwrap();
    draft.set("lfo1.origin", json!("free")).unwrap();
    draft.set_plain("lfo1.rate", 2.).unwrap();
    let mut h = mod_harness(draft);
    h.run_steps(4);
    assert_eq!(
        h.query_all_by_label_contains("sine · 2.00 Hz · free · On")
            .count(),
        1
    );
    assert!(
        !h.get_by_label("Free rate · lfo1.rate")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.query_all_by_label_contains("Free rate is inactive while a musical division is selected")
            .count()
            == 0
    );
    assert!(
        h.get_by_label("Width · lfo1.width")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn lfo_section_width_and_step_count_follow_shape_activity() {
    let mut draft = fixture();
    draft.set("lfo1.shape", json!("pulse")).unwrap();
    let mut h = mod_harness(draft);
    h.run_steps(4);
    assert!(
        !h.get_by_label("Width · lfo1.width")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_label("Step count · lfo1.count")
            .accesskit_node()
            .is_disabled()
    );

    h.state_mut().1.set("lfo1.shape", json!("steps")).unwrap();
    h.run_steps(4);
    assert!(
        h.get_by_label("Width · lfo1.width")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !h.get_by_label("Step count · lfo1.count")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(
        h.query_all_by_label("Step 1 · lfo1.step.1.value").count(),
        1
    );
}

fn glide_harness() -> Harness<'static, (Editor, Draft)> {
    let mut draft = fixture();
    draft.set_plain("glide.time", 0.065).unwrap();
    Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Oscillators,
                    ..Editor::default()
                },
                draft,
            ),
        )
}

#[test]
fn confirming_glide_exact_entry_without_typing_preserves_value() {
    let mut h = glide_harness();
    h.run_steps(4);
    h.get_by_label("Glide time · glide.time")
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.plain("glide.time"), Some(0.065));
}

#[test]
fn glide_exact_entry_accepts_seconds_and_milliseconds() {
    for (text, expected) in [("0.25 s", 0.25), ("250 ms", 0.25)] {
        let mut h = glide_harness();
        h.run_steps(4);
        h.get_by_label("Glide time · glide.time")
            .click_modifiers(egui::Modifiers::COMMAND);
        h.run_steps(4);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(2);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert_eq!(h.state().1.plain("glide.time"), Some(expected), "{text}");
    }
}

#[test]
fn oscillators_page_exposes_voice_and_routing_controls() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Oscillators,
                    ..Editor::default()
                },
                fixture(),
            ),
        );
    h.run_steps(4);
    for label in [
        "Voice mode · mode",
        "Polyphony · polyphony",
        "Filter routing · routing",
        "Glide trigger · glide.trigger",
        "Glide type · glide.type",
        "Glide time · glide.time",
    ] {
        assert_eq!(h.query_all_by_label(label).count(), 1, "{label}");
    }
}

fn voice_harness_with_draft(
    draft: Draft,
    width: f32,
    height: f32,
) -> Harness<'static, (Editor, Draft)> {
    Harness::builder()
        .with_size(vec2(width, height))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Oscillators,
                    ..Editor::default()
                },
                draft,
            ),
        )
}

#[test]
fn voice_section_exposes_conditional_enabled_states_and_integer_keyboard_input() {
    let mut draft = fixture();
    draft.set("polyphony", json!(4)).unwrap();
    let mut h = voice_harness_with_draft(draft, 1280., 900.);
    h.run_steps(4);
    assert!(
        !h.get_by_label("Polyphony · polyphony")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_label("Glide trigger · glide.trigger")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_label("Glide type · glide.type")
            .accesskit_node()
            .is_disabled()
    );

    h.get_by_label("Polyphony · polyphony").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["polyphony"], json!(5));

    h.state_mut().1.set("mode", json!("mono")).unwrap();
    h.run_steps(4);
    assert!(
        h.get_by_label("Polyphony · polyphony")
            .accesskit_node()
            .is_disabled()
    );
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["polyphony"], json!(5));

    h.state_mut().1.set_plain("glide.time", 0.2).unwrap();
    h.run_steps(4);
    assert!(
        !h.get_by_label("Glide trigger · glide.trigger")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !h.get_by_label("Glide type · glide.type")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.query_all_by_label_contains("Mono · 1 shared voice · 200.0 ms glide")
            .count()
            > 0
    );
}

#[test]
fn compact_voice_section_uses_deterministic_wrapped_rows_without_overlap() {
    let mut h = voice_harness_with_draft(fixture(), 360., 1100.);
    h.run_steps(4);
    let mode = h.get_by_label("Voice mode · mode").rect();
    let polyphony = h.get_by_label("Polyphony · polyphony").rect();
    let routing = h.get_by_label("Filter routing · routing").rect();
    let glide = h.get_by_label("Glide time · glide.time").rect();
    let trigger = h.get_by_label("Glide trigger · glide.trigger").rect();
    let glide_type = h.get_by_label("Glide type · glide.type").rect();
    assert!(
        (mode.top() - polyphony.top()).abs() < 40.,
        "compact first-row mismatch: {mode:?} {polyphony:?}"
    );
    assert!(
        routing.top() > mode.top() + 40.,
        "routing did not wrap: {mode:?} {routing:?}"
    );
    assert!(
        (routing.top() - glide.top()).abs() < 40.,
        "compact routing/glide row mismatch: {routing:?} {glide:?}"
    );
    assert!(
        (trigger.top() - glide_type.top()).abs() < 1.,
        "compact glide-choice row mismatch: {trigger:?} {glide_type:?}"
    );
    assert!(
        trigger.top() > glide.top() + 40.,
        "glide choices did not wrap: {glide:?} {trigger:?}"
    );
    for (name, a, b) in [
        ("mode/polyphony", mode, polyphony),
        ("routing/glide", routing, glide),
        ("trigger/glide type", trigger, glide_type),
    ] {
        assert!(
            a.right() <= b.left() + 1.
                || b.right() <= a.left() + 1.
                || a.bottom() <= b.top() + 1.
                || b.bottom() <= a.top() + 1.,
            "{name} overlap: {a:?} {b:?}"
        );
    }
}

#[test]
fn voice_bass_to_lead_edit_preserves_unrelated_routes_and_sound_state() {
    let route = json!({"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.4});
    let draft = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        json!({
            "version":1,
            "set":{"osc1.level":0.35,"filter1.cutoff":0.18},
            "route":[route.clone()]
        }),
    )
    .unwrap();
    let mut h = voice_harness_with_draft(draft, 1280., 900.);
    h.run_steps(4);
    h.state_mut().1.set("mode", json!("mono")).unwrap();
    h.state_mut().1.set("polyphony", json!(1)).unwrap();
    h.state_mut().1.set_plain("glide.time", 0.18).unwrap();
    h.state_mut()
        .1
        .set("glide.trigger", json!("legato"))
        .unwrap();
    h.state_mut().1.set("glide.type", json!("rate")).unwrap();
    h.state_mut().1.set_plain("filter1.cutoff", 4000.).unwrap();
    h.run_steps(4);
    let patch = h.state().1.patch();
    assert_eq!(patch["route"], json!([route]));
    assert_eq!(patch["set"]["osc1.level"], json!(0.35));
    assert_eq!(patch["set"]["mode"], json!("mono"));
    assert_eq!(patch["set"]["glide.trigger"], json!("legato"));
    assert_eq!(patch["set"]["glide.type"], json!("rate"));
    assert!(
        h.query_all_by_label_contains("Mono · 1 shared voice · 180.0 ms glide")
            .count()
            > 0
    );
}

#[test]
fn instrument_overview_modulation_card_is_visible_and_navigates() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d, mappings): &mut (Editor, Draft, Vec<Mapping>)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        mappings,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), fixture(), mappings()),
        );
    h.run_steps(4);
    assert_eq!(h.query_all_by_label("lfo1 overview waveform").count(), 1);
    assert!(
        h.query_all_by_label_contains("→ filter1.cutoff").count() > 0,
        "route destination row missing"
    );
    h.get_by_label("Edit modulation").click();
    h.run_steps(3);
    assert_eq!(h.state().0.page, Page::Mod);
    assert_eq!(h.query_all_by_label("lfo1 waveform preview").count(), 1);
}

#[test]
fn detailed_sound_pages_show_contextual_destination_feedback() {
    let factory = rizz_dsp::forge::presets::find("Deep Diction").unwrap();
    for (page, feedback) in [
        (Page::Oscillators, "osc1.pos ← lfo1 depth 0.24"),
        (Page::Filter, "filter1.cutoff ← lfo1 depth 0.27"),
    ] {
        let draft = Draft::new(
            Target {
                track: TrackId::new(),
                slot: DeviceId::new(),
                revision: 1,
            },
            serde_json::from_str(&factory.patch_json()).unwrap(),
        )
        .unwrap();
        let mut h = Harness::builder()
            .with_size(vec2(1280., 720.))
            .with_context_setup(theme::install)
            .build_ui_state(
                |ui, (e, d): &mut (Editor, Draft)| {
                    e.show(ui, d, Inputs::default());
                },
                (
                    Editor {
                        page,
                        ..Editor::default()
                    },
                    draft,
                ),
            );
        h.run_steps(4);
        assert!(
            h.query_all_by_label_contains(feedback).count() > 0,
            "missing {feedback}"
        );
        if page == Page::Oscillators {
            let voice = h.get_by_label("Voice mode · mode").rect();
            assert!(voice.bottom() <= 720., "voice routing clipped: {voice:?}");
        }
    }
}

#[test]
fn voice_routing_shows_glide_destination_feedback() {
    let draft = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        json!({"version":1,"set":{},"route":[{"slot":1,"source":"lfo1","dest":"glide.time","depth":0.2}]}),
    )
    .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Oscillators,
                    ..Editor::default()
                },
                draft,
            ),
        );
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains("glide.time ← lfo1 depth 0.20")
            .count()
            > 0
    );
}

#[test]
fn wide_oscillator_page_groups_control_rows_and_keeps_voice_routing_visible() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Oscillators,
                    ..Editor::default()
                },
                fixture(),
            ),
        );
    h.run_steps(4);
    let position = h.get_by_label("Position · osc1.pos").rect();
    let level = h.get_by_label("Level · osc1.level").rect();
    let warp = h.get_by_label("Warp · osc1.warp.amount").rect();
    assert!(
        (position.top() - level.top()).abs() < 1. && (position.top() - warp.top()).abs() < 1.,
        "oscillator primary row: {position:?} / {level:?} / {warp:?}"
    );
    let unison = h.get_by_label("Unison · osc1.unison").rect();
    let detune = h.get_by_label("Detune · osc1.detune").rect();
    let random = h.get_by_label("Random · osc1.random").rect();
    assert!(
        unison.top() > position.bottom()
            && (unison.top() - detune.top()).abs() < 1.
            && (unison.top() - random.top()).abs() < 1.,
        "oscillator tuning row: {position:?} / {unison:?} / {detune:?} / {random:?}"
    );
    let voice = h.get_by_label("Voice mode · mode").rect();
    assert!(voice.bottom() <= 720., "voice routing clipped: {voice:?}");
}

#[test]
fn wide_mod_page_places_matrix_in_initial_viewport() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                fixture(),
            ),
        );
    h.run_steps(4);
    let source = h.get_by_label("Matrix slot 1 · Source").rect();
    assert!(source.left() > 830., "{source:?}");
    assert!(source.top() < 720., "{source:?}");
    let add = h.get_by_label("Matrix slot 2 · Add route").rect();
    assert!(add.bottom() <= 720., "{add:?}");
}

#[test]
fn modulation_travel_is_exposed_on_routed_scalar_controls() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), fixture()),
        );
    h.run_steps(4);
    let slider = h.get_by_label("Cutoff · filter1.cutoff");
    let help = slider.accesskit_node().description().unwrap();
    assert!(
        help.contains("Potential modulation travel spans 21%–85%"),
        "{help}"
    );
    assert!(
        help.contains("static depth bound, not live playback"),
        "{help}"
    );

    h.state_mut().0.page = Page::Filter;
    h.run_steps(4);
    let knob = h.get_by_label("Cutoff · filter1.cutoff");
    let help = knob.accesskit_node().description().unwrap();
    assert!(
        help.contains("Potential modulation travel spans 21%–85%"),
        "{help}"
    );
}

#[test]
fn osc1_position_control_exposes_modulation_travel_in_accessible_help() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Oscillators,
                    ..Editor::default()
                },
                factory_draft("Deep Diction"),
            ),
        );
    h.run_steps(4);
    let control = h.get_by_label("Position · osc1.pos");
    let help = control.accesskit_node().description().unwrap();
    let travel = h.state().1.modulation_travel("osc1.pos").unwrap();
    let expected = format!(
        "Potential modulation travel spans {:.0}%–{:.0}%",
        travel.low * 100.,
        travel.high * 100.
    );
    assert!(help.contains(&expected), "{help}");
    assert!(
        help.contains("static depth bound, not live playback"),
        "{help}"
    );
}

#[test]
fn production_rotary_controls_cover_oscillator_and_voice_scalars() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);

    let warp = "Warp · osc1.warp.amount";
    h.get_by_label(warp).focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.warp.amount"], json!(0.01));

    let glide = "Glide time · glide.time";
    let node = h.get_by_label(glide).accesskit_node();
    assert_eq!(node.min_numeric_value(), Some(0.));
    assert_eq!(node.max_numeric_value(), Some(1.));
    h.get_by_label(glide)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("0.25".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let expected = params::V1::get("glide.time")
        .unwrap()
        .normalize(0.25)
        .unwrap();
    assert_eq!(h.state().1.patch()["set"]["glide.time"], json!(expected));
    assert_eq!(h.state().1.plain("glide.time"), Some(0.25));
}

#[test]
fn cohesive_env1_adsr_section_exposes_feedback_precision_and_exact_entry() {
    let mut h = Harness::builder()
        .with_size(vec2(420., 1100.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                fixture(),
            ),
        );
    h.run_steps(5);
    for label in [
        "Envelope 1 preview",
        "Attack · env1.attack",
        "Decay · env1.decay",
        "Sustain · env1.sustain",
        "Release · env1.release",
        "Attack bend · env1.attack_curve",
        "Decay bend · env1.decay_curve",
        "Release bend · env1.release_curve",
        "Retrigger · env1.retrigger",
    ] {
        assert_eq!(h.query_all_by_label(label).count(), 1, "{label}");
    }

    assert_eq!(h.query_all_by_label_contains("held while gated").count(), 1);
    assert_eq!(
        h.query_all_by_label_contains("new gates attack again")
            .count(),
        1
    );

    let attack = "Attack · env1.attack";
    let node = h.get_by_label(attack).accesskit_node();
    assert!((node.numeric_value_step().unwrap() - 0.01).abs() < 1e-6);
    h.get_by_label(attack).focus();
    h.run_steps(2);
    let before = h.state().1.patch()["set"].get("env1.attack").cloned();
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    h.run_steps(3);
    let fine = h.state().1.patch()["set"]["env1.attack"].as_f64().unwrap();
    let opening = before
        .as_ref()
        .and_then(|wire| wire.as_f64())
        .unwrap_or(0.0005);
    assert!(
        (fine - opening - 0.001).abs() < 1e-9,
        "fine attack wire {fine}, opening {opening}"
    );

    h.get_by_label(attack)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("0.25".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let typed = h.state().1.patch()["set"]["env1.attack"].as_f64().unwrap();
    assert!((typed - 0.025).abs() < 1e-9, "typed wire {typed}");

    h.state_mut()
        .1
        .set("env1.retrigger", json!("legato"))
        .unwrap();
    h.run_steps(4);
    assert!(
        h.state().1.patch()["set"]["env1.retrigger"] == json!("legato"),
        "retrigger did not remain canonical patch state"
    );
}

#[test]
fn production_rotary_controls_cover_macro_envelope_and_lfo_scalars() {
    let mut draft = fixture();
    draft.set("lfo1.sync", json!("free")).unwrap();
    draft.set("lfo1.shape", json!("steps")).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                draft,
            ),
        );
    h.run_steps(4);
    for label in [
        "Free rate · lfo1.rate",
        "Phase · lfo1.phase",
        "Attack · env1.attack",
        "Decay · env1.decay",
        "Release bend · env1.release_curve",
        "Step 1 · lfo1.step.1.value",
        "Glide 1 · lfo1.step.1.glide",
    ] {
        assert_eq!(h.query_all_by_label(label).count(), 1, "{label}");
    }

    let decay_before = h.state().1.plain("env1.decay").unwrap();
    h.get_by_label("Decay · env1.decay").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(h.state().1.plain("env1.decay").unwrap() > decay_before);

    let rate_before = h.state().1.plain("lfo1.rate").unwrap();
    h.get_by_label("Free rate · lfo1.rate").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(h.state().1.plain("lfo1.rate").unwrap() > rate_before);

    h.get_by_label("Step 1 · lfo1.step.1.value").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(h.state().1.plain("lfo1.step.1.value").unwrap() > 0.);
    h.get_by_label("Glide 1 · lfo1.step.1.glide").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["lfo1.step.1.glide"], json!(0.01));

    let depth_before = h.state().1.plain("matrix.1.depth").unwrap();
    h.get_by_label("Depth · matrix.1.depth").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(h.state().1.plain("matrix.1.depth").unwrap() > depth_before);
    assert!(h.state().1.patch()["set"].get("matrix.1.depth").is_some());

    h.state_mut().0.page = Page::Instrument;
    h.run_steps(5);
    h.get_by_label("Macro 1 · macro1").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["macro1"], json!(0.01));
}

fn playable_harness(size: egui::Vec2) -> Harness<'static, (Editor, Draft)> {
    Harness::builder()
        .with_size(size)
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Playable,
                    ..Editor::default()
                },
                fixture(),
            ),
        )
}

#[test]
fn playable_surface_exposes_seven_controls_focus_exact_entry_and_feedback() {
    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    for label in [
        "Cutoff · filter1.cutoff",
        "Cutoff · filter2.cutoff",
        "Position · osc1.pos",
        "Position · osc2.pos",
        "Level · osc1.level",
        "Level · osc2.level",
        "Glide time · glide.time",
    ] {
        assert_eq!(h.query_all_by_label(label).count(), 1, "{label}");
    }
    let cutoff = h.get_by_label("Cutoff · filter1.cutoff");
    assert!(
        (cutoff.rect().width() - 76.).abs() < 1.,
        "{:?}",
        cutoff.rect()
    );
    cutoff.click();
    h.run_steps(2);
    assert!(h.get_by_label("Cutoff · filter1.cutoff").is_focused());
    for label in [
        "Cutoff · filter2.cutoff",
        "Position · osc1.pos",
        "Position · osc2.pos",
        "Level · osc1.level",
        "Level · osc2.level",
        "Glide time · glide.time",
    ] {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        assert!(h.get_by_label(label).is_focused(), "forward Tab to {label}");
    }
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(
        h.get_by_label("Cutoff · filter1.cutoff").is_focused(),
        "forward Tab wraps to the first playable control"
    );
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    h.run_steps(2);
    assert!(
        h.get_by_label("Glide time · glide.time").is_focused(),
        "reverse Tab wraps to the last playable control"
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    for label in [
        "Cutoff · filter1.cutoff",
        "Cutoff · filter2.cutoff",
        "Position · osc1.pos",
        "Position · osc2.pos",
        "Level · osc1.level",
        "Level · osc2.level",
        "Glide time · glide.time",
    ] {
        assert!(
            !h.get_by_label(label).is_focused(),
            "Escape then Tab must allow focus to leave {label}"
        );
    }
    assert!(
        [
            "Apply",
            "Cancel",
            "Instrument",
            "Playable",
            "Oscillators",
            "Filter",
            "Mod"
        ]
        .into_iter()
        .any(|label| h.get_by_label(label).is_focused()),
        "Escape then Tab must reach chrome outside the rotary surface"
    );
    h.get_by_label("Cutoff · filter2.cutoff")
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("1.25 kHz".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((h.state().1.plain("filter2.cutoff").unwrap() - 1250.).abs() < 1e-6);
    assert!(
        h.query_all_by_label_contains("filter1.cutoff ← lfo1")
            .count()
            > 0
    );
}

#[test]
fn playable_rotary_invalid_exact_entry_stays_retryable_and_escape_cancels() {
    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let opening = h.state().1.patch().clone();
    let label = "Cutoff · filter1.cutoff";
    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("not a number".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(
        h.query_all_by_label("Enter a number for filter1.cutoff")
            .count(),
        1
    );
    assert_eq!(
        h.get_by_role(egui::accesskit::Role::TextInput)
            .accesskit_node()
            .data()
            .invalid(),
        Some(egui::accesskit::Invalid::True),
        "malformed exact entry exposes AccessKit invalid state"
    );

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("1.25 kHz".into()));
    h.run_steps(2);
    h.get_by_label("Cutoff · filter2.cutoff").click();
    h.run_steps(4);
    assert_eq!(
        h.state().1.patch(),
        &opening,
        "focus loss before confirmation must cancel a corrected retry"
    );
    assert_eq!(
        h.query_all_by_label("Enter a number for filter1.cutoff")
            .count(),
        0,
        "cancelling a corrected retry clears the transient invalid-entry error"
    );

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("1.25 kHz".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((h.state().1.plain("filter1.cutoff").unwrap() - 1250.).abs() < 1e-6);
    assert_eq!(
        h.query_all_by_label("Enter a number for filter1.cutoff")
            .count(),
        0,
        "successful retry clears the invalid-entry error"
    );

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("not a number".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("1.25 kHz".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((h.state().1.plain("filter1.cutoff").unwrap() - 1250.).abs() < 1e-6);
    assert_eq!(
        h.query_all_by_label("Enter a number for filter1.cutoff")
            .count(),
        0,
        "successful unchanged-value retry clears the invalid-entry error"
    );

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("2 kHz".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!((h.state().1.plain("filter1.cutoff").unwrap() - 1250.).abs() < 1e-6);
}

#[test]
fn playable_surface_flow_wraps_without_shrinking_at_narrow_width() {
    let mut h = playable_harness(vec2(380., 720.));
    h.run_steps(4);
    let first = h.get_by_label("Cutoff · filter1.cutoff").rect();
    let glide = h.get_by_label("Glide time · glide.time").rect();
    assert!((first.width() - 60.).abs() < 1., "{first:?}");
    assert!(glide.top() > first.top() + 60., "{first:?} {glide:?}");
    assert!(
        glide.top() - first.bottom() >= 15.,
        "tag strip must not overlap wrapped captions: {first:?} {glide:?}"
    );
}

#[test]
fn playable_tab_wrap_scrolls_wrapped_control_into_view() {
    let mut h = playable_harness(vec2(240., 260.));
    h.run_steps(4);
    let initial_glide = h.get_by_label("Glide time · glide.time").rect();
    h.get_by_label("Cutoff · filter1.cutoff").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    h.run_steps(8);
    let wrapped_glide = h.get_by_label("Glide time · glide.time").rect();
    assert!(h.get_by_label("Glide time · glide.time").is_focused());
    assert!(
        wrapped_glide.top() < initial_glide.top() - 100.,
        "wrapped focus must scroll toward the target: initial {initial_glide:?}, wrapped {wrapped_glide:?}"
    );
}

#[test]
fn detailed_filter_knob_uses_canonical_normalized_contract() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 1400.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Filter,
                    ..Editor::default()
                },
                fixture(),
            ),
        );
    h.run_steps(4);
    let label = "Cutoff · filter1.cutoff";
    let node = h.get_by_label(label).accesskit_node();
    assert_eq!(node.min_numeric_value(), Some(0.));
    assert_eq!(node.max_numeric_value(), Some(1.));
    assert!((node.numeric_value_step().unwrap() - 0.01).abs() < 1e-6);

    h.get_by_label(label).click();
    h.run_steps(2);
    assert!(h.get_by_label(label).is_focused());
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    let wire = h.state().1.patch()["set"]["filter1.cutoff"]
        .as_f64()
        .unwrap();
    assert!((wire - 0.544).abs() < 1e-6, "coarse wire: {wire}");

    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    h.run_steps(3);
    let wire = h.state().1.patch()["set"]["filter1.cutoff"]
        .as_f64()
        .unwrap();
    assert!((wire - 0.545).abs() < 1e-6, "fine wire: {wire}");

    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::ArrowRight);
    h.run_steps(3);
    let wire = h.state().1.patch()["set"]["filter1.cutoff"]
        .as_f64()
        .unwrap();
    assert!((wire - 0.545).abs() < 1e-6, "host-reserved wire: {wire}");

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("1.25 kHz".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let descriptor = params::V1::get("filter1.cutoff").unwrap();
    let expected = descriptor.normalize(1250.).unwrap();
    let wire = h.state().1.patch()["set"]["filter1.cutoff"]
        .as_f64()
        .unwrap();
    assert!(
        (wire - expected).abs() < 1e-6,
        "typed wire: {wire}, expected {expected}"
    );

    h.key_press(egui::Key::Home);
    h.run_steps(3);
    let default_wire = descriptor.normalize(f64::from(descriptor.default)).unwrap();
    let wire = h.state().1.patch()["set"]["filter1.cutoff"]
        .as_f64()
        .unwrap();
    assert!(
        (wire - default_wire).abs() < 1e-6,
        "reset wire: {wire}, expected {default_wire}"
    );
}

#[test]
fn confirming_envelope_exact_entry_without_typing_preserves_log_value() {
    for plain in [
        0.001234567,
        0.001,
        0.002,
        0.005,
        0.01,
        0.02,
        0.05,
        0.1,
        0.2,
        0.5,
    ] {
        let mut draft = fixture();
        draft.set_plain("env1.decay", plain).unwrap();
        let opening = draft.patch().clone();
        let mut h = Harness::builder()
            .with_size(vec2(1280., 900.))
            .with_context_setup(theme::install)
            .build_ui_state(
                move |ui, (e, d): &mut (Editor, Draft)| {
                    e.show(ui, d, Inputs::default());
                },
                (
                    Editor {
                        page: Page::Mod,
                        ..Editor::default()
                    },
                    draft,
                ),
            );
        h.run_steps(4);
        h.get_by_label("Decay · env1.decay")
            .click_modifiers(egui::Modifiers::COMMAND);
        h.run_steps(4);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert_eq!(
            h.state().1.patch()["set"]["env1.decay"],
            opening["set"]["env1.decay"],
            "plain {plain} rewritten"
        );
    }
}

#[test]
fn mod_page_keeps_gate_preview_when_rate_pattern_hides_waveform() {
    let mut draft = fixture();
    draft.set_plain("lfo1.delay", 0.5).unwrap();
    let steps: Vec<_> = ["1/4", "1/8"]
        .iter()
        .map(|rate| json!({"length":"1/2","rate":rate}))
        .collect();
    draft
        .pattern("lfo1.pattern", Some(json!({"mode":"reset","steps":steps})))
        .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1120., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                draft,
            ),
        );
    h.run_steps(4);
    assert_eq!(
        h.query_all_by_label("lfo1 delay and fade preview").count(),
        1
    );
    assert_eq!(
        h.query_all_by_label("lfo1 rate pattern structure").count(),
        1
    );
    assert_eq!(h.query_all_by_label("lfo1 waveform preview").count(), 0);
}

#[test]
fn instrument_columns_keep_scalar_captions_visible_at_narrow_width() {
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(1040., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), fixture()),
        );
    h.run_steps(4);
    for caption in [
        "Position",
        "Level",
        "Cutoff",
        "Resonance",
        "Attack",
        "Decay",
        "Sustain",
        "Release",
    ] {
        assert!(
            h.query_all_by_label(caption).count() > 0,
            "missing visible caption {caption}"
        );
    }
}

#[test]
fn keyboard_preset_browsing_previews_and_cancel_restores_opening_sound() {
    let draft = fixture();
    let opening = draft.patch().clone();
    let presets = bank(&draft);
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d, action): &mut (Editor, Draft, Option<Action>)| {
                if let Some(next) = e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                ) {
                    *action = Some(next);
                }
            },
            (Editor::default(), draft, None),
        );
    h.run_steps(4);
    h.get_by_label("Find preset").click();
    h.run_steps(2);
    h.event(egui::Event::Text("study".into()));
    h.run_steps(2);

    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().1.name(), "Study 002");
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().1.name(), "Study 003");
    assert!(
        h.query_all_by_label("2 of 127 · 128 total").count() > 0,
        "browser cursor status"
    );
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(h.state().1.name(), "Study 002");
    assert_ne!(h.state().1.patch(), &opening);

    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(h.state().2, Some(Action::Cancel));
    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(h.state().1.name(), "Wobble 1/8T");
    assert!(h.state().1.request().is_none());
}

#[test]
fn scoped_preset_clear_restores_selected_identity_in_zero_match_and_compact_lists() {
    let draft = fixture();
    let presets = bank(&draft);
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Find preset").click();
    h.run_steps(2);
    h.event(egui::Event::Text("deep".into()));
    h.run_steps(3);
    assert!(h.query_all_by_label("No matches").count() > 0);
    assert!(h.query_all_by_label("0 / 128").count() > 0);
    assert_eq!(h.query_all_by_label("Clear preset search").count(), 1);
    assert!(
        h.get_by_label("Find preset").is_focused(),
        "search focus before Escape"
    );

    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().0.browser.query(), "");
    assert_eq!(h.state().0.browser.cursor(), Some(0));

    h.event(egui::Event::Text("deep".into()));
    h.run_steps(3);
    h.get_by_label("Clear preset search").click();
    h.run_steps(3);
    assert_eq!(h.state().0.browser.query(), "");
    assert_eq!(h.state().0.browser.cursor(), Some(0));
    assert!(h.query_all_by_label("1 of 128 · 128 total").count() > 0);

    h.get_by_label("Choose preset").click();
    h.run_steps(4);
    assert!(
        h.query_all_by_label("Wobble 1/8T").any(|row| {
            row.accesskit_node()
                .description()
                .is_some_and(|description| description.contains("Keyboard cursor"))
        }),
        "compact browser row exposes restored keyboard cursor"
    );
}

#[test]
fn enter_on_open_picker_without_row_activation_does_not_preview_or_replace_sound() {
    let presets = bank(&fixture());
    let mut draft = fixture();
    draft.set_plain("osc1.pos", 0.62).unwrap();
    let opening = draft.patch().clone();
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Choose preset").click();
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(h.state().1.name(), "Wobble 1/8T");
}

#[test]
fn open_picker_enter_activates_the_visible_keyboard_cursor_row() {
    let draft = fixture();
    let presets = bank(&draft);
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Find preset").click();
    h.run_steps(2);
    h.event(egui::Event::Text("study".into()));
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(h.state().1.name(), "Study 003");

    h.get_by_label("Choose preset").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Study 004");
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 004")
            .is_focused(),
        "keyboard cursor row should own activation focus"
    );
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Study 004");
    assert!(h.state().0.browser.query().is_empty());
}

#[test]
fn open_picker_keyboard_cursor_does_not_trap_reverse_tab_focus() {
    let draft = fixture();
    let presets = bank(&draft);
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Find preset").click();
    h.run_steps(2);
    h.event(egui::Event::Text("study".into()));
    h.run_steps(2);
    h.get_by_label("Choose preset").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Study 004");
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 004")
            .is_focused()
    );

    for _ in 0..2 {
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
        h.run_steps(2);
    }
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 002")
            .is_focused(),
        "reverse Tab focus must remain on the user-focused row"
    );
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Study 002");
    assert!(h.state().0.browser.query().is_empty());
}

#[test]
fn unfiltered_picker_enter_activation_closes_and_disarms_row_preview() {
    let draft = fixture();
    let opening = draft.patch().clone();
    let presets = bank(&draft);
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Choose preset").click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Study 002");
    assert_ne!(h.state().1.patch(), &opening);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Study 002");
    assert_eq!(
        h.query_all_by_label("Study 003").count(),
        0,
        "confirmed unfiltered picker must close"
    );
    for _ in 0..3 {
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(2);
    }
    assert_eq!(h.state().1.name(), "Study 002");
}

#[test]
fn arrows_after_tab_leaves_preset_rows_do_not_preview_or_replace_sound() {
    let draft = fixture();
    let opening = draft.patch().clone();
    let presets = bank(&draft);
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Find preset").click();
    h.run_steps(2);
    h.event(egui::Event::Text("study".into()));
    h.run_steps(2);
    h.get_by_label("Choose preset").click();
    h.run_steps(4);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Study 002");
    assert_ne!(h.state().1.patch(), &opening);
    let focused_preview = h.state().1.patch().clone();
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 002")
            .is_focused(),
        "keyboard cursor row should initially own focus"
    );
    for _ in 0..5 {
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
        h.run_steps(2);
    }
    assert!(
        !h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 002")
            .is_focused(),
        "test setup must move focus outside the preset rows"
    );
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &focused_preview);
    assert_eq!(h.state().1.name(), "Study 002");
}

#[test]
fn compact_open_preset_list_accepts_arrow_navigation_without_search_focus() {
    let draft = fixture();
    let presets = bank(&draft);
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Choose preset").click();
    h.run_steps(4);
    assert!(
        h.query_all_by_label("Study 002").count() > 0,
        "preset popup open"
    );
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().1.name(), "Study 002");
    assert_eq!(h.state().0.browser.cursor(), Some(1));
}

#[test]
fn custom_preset_capture_is_hidden_until_host_opts_in() {
    let draft = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(900., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    assert_eq!(h.query_all_by_label("Custom preset name").count(), 0);
    assert_eq!(h.query_all_by_label("Save custom preset").count(), 0);
}

#[test]
fn save_custom_preset_returns_validated_candidate_without_mutating_draft() {
    let mut draft = fixture();
    draft.set_plain("osc1.pos", 0.625).unwrap();
    let before = draft.patch().clone();
    let presets = bank(&draft);
    let mappings = mappings();
    let expected_mappings = mappings.clone();
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(900., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d, action): &mut (Editor, Draft, Option<Action>)| {
                if let Some(next) = e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        mappings: &mappings,
                    },
                ) {
                    *action = Some(next);
                }
            },
            (
                Editor::default().with_custom_preset_capture(true),
                draft,
                None,
            ),
        );
    h.run_steps(4);
    h.get_by_label("Custom preset name").click();
    h.run_steps(2);
    h.event(egui::Event::Text("  My Bass  ".into()));
    h.run_steps(3);
    assert_eq!(h.state().0.save_name, "  My Bass  ", "typed custom name");
    h.get_by_label("Save custom preset").click();
    h.run_steps(3);

    let preset = h
        .state()
        .0
        .save_preset_request
        .clone()
        .unwrap_or_else(|| panic!("expected save preset request"));
    assert_eq!(preset.name, "My Bass");
    assert_eq!(preset.patch["preset"], json!("My Bass"));
    assert_eq!(preset.patch["set"]["osc1.pos"], before["set"]["osc1.pos"]);
    assert_eq!(preset.mappings, expected_mappings);
    assert_eq!(h.state().1.patch(), &before);
    assert_eq!(h.state().1.name(), "Wobble 1/8T");
}

#[test]
fn custom_preset_name_conflicts_disable_host_save_request() {
    let draft = fixture();
    let presets = bank(&draft);
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(900., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d, action): &mut (Editor, Draft, Option<Action>)| {
                if let Some(next) = e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                ) {
                    *action = Some(next);
                }
            },
            (
                Editor::default().with_custom_preset_capture(true),
                draft,
                None,
            ),
        );
    h.run_steps(4);
    h.get_by_label("Custom preset name").click();
    h.run_steps(2);
    h.event(egui::Event::Text("wobble 1/8t".into()));
    h.run_steps(3);
    assert!(
        h.query_all_by_label("Forge preset name conflicts with the factory library")
            .count()
            > 0,
        "factory conflict warning"
    );
    h.get_by_label("Save custom preset").click();
    h.run_steps(2);
    assert_eq!(h.state().2, None);
}

#[test]
fn enter_previews_first_preset_match() {
    let draft = fixture();
    let presets = bank(&draft);
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Find preset").click();
    h.run_steps(2);
    h.event(egui::Event::Text("study".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().1.name(), "Study 002");
}

#[test]
fn preset_search_matches_metadata_tokens() {
    let draft = fixture();
    let presets = {
        let factory = rizz_dsp::forge::presets::find("Deep Diction").unwrap();
        vec![Preset {
            name: factory.name.into(),
            patch: serde_json::from_str(&factory.patch_json()).unwrap(),
            mappings: vec![],
        }]
    };

    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(760., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Find preset").click();
    h.run_steps(2);
    h.event(egui::Event::Text("genre:dubstep vowel".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().1.name(), "Deep Diction");

    h.get_by_label("Choose preset").click();
    h.run_steps(3);
    assert!(
        h.query_all_by_label("Deep Diction").any(|row| {
            row.accesskit_node()
                .description()
                .is_some_and(|description| {
                    description.contains("Factory metadata: Wobble · dubstep · vowel")
                })
        }),
        "factory preset row metadata"
    );
}

#[test]
fn preset_row_metadata_activates_factory_choice() {
    let draft = fixture();
    let presets: Vec<_> = rizz_dsp::forge::presets::ALL
        .iter()
        .filter(|preset| preset.bank == "Wobble")
        .take(3)
        .map(|factory| Preset {
            name: factory.name.into(),
            patch: serde_json::from_str(&factory.patch_json()).unwrap(),
            mappings: vec![],
        })
        .collect();
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Choose preset").click();
    h.run_steps(4);
    let row = h.get_by_label("Flood Lock").rect();
    let pos = pos2(row.right() - 8., row.center().y);
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Flood Lock");
}

#[test]
fn preset_metadata_shortcut_filters_and_focuses_search() {
    let draft = fixture();
    let presets: Vec<_> = rizz_dsp::forge::presets::ALL
        .iter()
        .filter(|preset| preset.bank == "Wobble")
        .take(3)
        .map(|factory| Preset {
            name: factory.name.into(),
            patch: serde_json::from_str(&factory.patch_json()).unwrap(),
            mappings: vec![],
        })
        .collect();
    assert_eq!(presets.len(), 3);
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Filter presets: wide sweep").click();
    h.run_steps(4);
    assert!(h.get_by_label("Find preset").is_focused());
    assert!(
        h.query_all_by_label("1 / 3").count() > 0,
        "metadata shortcut match count"
    );
}

#[test]
fn preset_metadata_shortcut_scopes_the_exact_factory_character() {
    let presets: Vec<_> = ["Parade Float", "Wobble 1/8T"]
        .into_iter()
        .map(|name| Preset::from_factory(rizz_dsp::forge::presets::find(name).unwrap()).unwrap())
        .collect();
    let mut draft = fixture();
    draft.select(&presets[0]).unwrap();
    let waveform = [0., 1., -1., 0.];
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        presets: &presets,
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    h.get_by_label("Filter presets: wide").click();
    h.run_steps(4);
    assert!(h.get_by_label("Find preset").is_focused());
    assert!(
        h.query_all_by_label("1 / 2").count() > 0,
        "exact metadata shortcut match count"
    );
}

#[test]
fn preset_search_and_keyboard_step_work_at_high_dpi() {
    for pixels_per_point in [1., 2.] {
        let draft = fixture();
        let presets = bank(&draft);
        let waveform = [0., 1., -1., 0.];
        let mut h = Harness::builder()
            .with_size(vec2(760., 1100.))
            .with_pixels_per_point(pixels_per_point)
            .with_context_setup(theme::install)
            .build_ui_state(
                move |ui, (e, d): &mut (Editor, Draft)| {
                    e.show(
                        ui,
                        d,
                        Inputs {
                            presets: &presets,
                            waveform: &waveform,
                            ..Inputs::default()
                        },
                    );
                },
                (Editor::default(), draft),
            );
        h.run_steps(4);
        h.get_by_label("Find preset").click();
        h.run_steps(2);
        h.event(egui::Event::Text("study 128".into()));
        h.run_steps(2);
        h.get_by_label("Choose preset").click();
        h.run_steps(3);
        h.get_by_label("Study 128").click();
        h.run_steps(3);
        assert_eq!(h.state().1.name(), "Study 128");

        h.get_by_label("Position · osc1.pos").focus();
        h.run_steps(2);
        h.key_press(egui::Key::ArrowRight);
        h.run_steps(3);
        assert_eq!(
            h.state().1.patch()["set"]["osc1.pos"],
            json!(0.51),
            "pixels_per_point={pixels_per_point}"
        );
    }
}

#[test]
fn instrument_overview_keyboard_step_is_width_independent() {
    for width in [440., 1120.] {
        let waveform = [0., 1., -1., 0.];
        let mut h = Harness::builder()
            .with_size(vec2(width, 1100.))
            .with_context_setup(theme::install)
            .build_ui_state(
                move |ui, (e, d): &mut (Editor, Draft)| {
                    e.show(
                        ui,
                        d,
                        Inputs {
                            waveform: &waveform,
                            ..Inputs::default()
                        },
                    );
                },
                (Editor::default(), fixture()),
            );
        h.run_steps(4);
        let label = "Position · osc1.pos";
        h.get_by_label(label).focus();
        h.run_steps(2);
        h.key_press(egui::Key::ArrowRight);
        h.run_steps(3);
        assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.51));
    }
}

#[test]
fn shared_scalar_slider_keyboard_updates_canonical_wire() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    let label = "Position · osc1.pos";
    let node = h.get_by_label(label);
    assert!(
        node.accesskit_node()
            .description()
            .unwrap()
            .contains("Sweep between table frames")
    );
    assert_eq!(node.accesskit_node().numeric_value_step(), Some(0.01));
    node.focus();
    h.run_steps(2);
    assert!(h.get_by_label(label).is_focused(), "{label}");
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    let value = h.state().patch()["set"]["osc1.pos"].as_f64().unwrap();
    assert!(value > 0.5, "osc1.pos after ArrowRight: {value}");
    assert!(value <= 0.51, "osc1.pos coarse step: {value}");
}

#[test]
fn shared_scalar_slider_compacts_within_narrow_width() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(240., 120.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (d, width): &mut (Draft, f32)| {
                if let Some(outcome) = scalar_slider(ui, d, "osc1.pos", "Position") {
                    *width = outcome.response.rect.width();
                }
            },
            (d, 0.),
        );
    h.run_steps(3);
    h.get_by_label("Position · osc1.pos");
    assert!(h.state().1 <= 240., "control width {}", h.state().1);
}

#[test]
fn shared_scalar_slider_typed_value_keeps_precision() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::SpinButton).click();
    h.run_steps(3);
    h.event(egui::Event::Text("0.625".into()));
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.625));
}

#[test]
fn shared_scalar_slider_double_click_rail_resets_default() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_step_dt(0.01)
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    h.get_by_label("Position · osc1.pos").click();
    h.run_steps(1);
    h.get_by_label("Position · osc1.pos").click();
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.));
}

#[test]
fn shared_scalar_slider_down_arrow_steps_without_moving_focus() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
                let _ = ui.button("Below");
            },
            d,
        );
    h.run_steps(3);
    let label = "Position · osc1.pos";
    h.get_by_label(label).focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.48));
    assert!(h.get_by_label(label).is_focused(), "{label}");
}

#[test]
fn shared_scalar_slider_accesskit_increment_is_width_independent() {
    for width in [720., 240.] {
        let d = fixture();
        let mut h = Harness::builder()
            .with_size(vec2(width, 160.))
            .with_context_setup(theme::install)
            .build_ui_state(
                |ui, d: &mut Draft| {
                    scalar_slider(ui, d, "osc1.pos", "Position");
                },
                d,
            );
        h.run_steps(3);
        h.get_by_label("Position · osc1.pos").increment_accesskit();
        h.run_steps(3);
        assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.51));
    }
}

#[test]
fn shared_scalar_slider_number_field_increment_is_width_independent() {
    for width in [720., 240.] {
        let d = fixture();
        let mut h = Harness::builder()
            .with_size(vec2(width, 160.))
            .with_context_setup(theme::install)
            .build_ui_state(
                |ui, d: &mut Draft| {
                    scalar_slider(ui, d, "osc1.pos", "Position");
                },
                d,
            );
        h.run_steps(3);
        h.get_by_role(egui::accesskit::Role::SpinButton)
            .increment_accesskit();
        h.run_steps(3);
        assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.51));
    }
}

#[test]
fn shared_scalar_slider_keyboard_step_preserves_entered_precision() {
    let mut d = fixture();
    d.set("osc1.pos", json!(0.624)).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    h.get_by_label("Position · osc1.pos").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.634));
}

#[test]
fn shared_scalar_slider_shift_arrow_uses_fine_step() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    h.get_by_label("Position · osc1.pos").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.501));
}

#[test]
fn shared_scalar_slider_number_field_arrows_preserve_precision() {
    let mut d = fixture();
    d.set("osc1.pos", json!(0.624)).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::SpinButton).click();
    h.run_steps(3);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.634));
}

#[test]
fn shared_scalar_slider_rail_accesskit_step_while_value_focused() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::SpinButton).click();
    h.run_steps(3);
    h.get_by_label("Position · osc1.pos").increment_accesskit();
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.51));
}

#[test]
fn shared_scalar_slider_number_field_accesskit_preserves_precision() {
    let mut d = fixture();
    d.set("osc1.pos", json!(0.6244)).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::SpinButton)
        .increment_accesskit();
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.6344));
}

#[test]
fn shared_scalar_slider_keyboard_reset_reports_canonical_change() {
    for key in [egui::Key::Home, egui::Key::Delete] {
        let d = fixture();
        let mut h = Harness::builder()
            .with_size(vec2(720., 160.))
            .with_context_setup(theme::install)
            .build_ui_state(
                |ui, (d, changes): &mut (Draft, Vec<ScalarChange>)| {
                    if let Some(outcome) = scalar_slider(ui, d, "osc1.pos", "Position") {
                        changes.push(outcome.canonical_change);
                    }
                },
                (d, Vec::new()),
            );
        h.run_steps(3);
        h.get_by_label("Position · osc1.pos").focus();
        h.run_steps(2);
        h.key_press(key);
        h.run_steps(3);
        assert_eq!(h.state().0.patch()["set"]["osc1.pos"], json!(0.));
        assert!(
            h.state().1.contains(&ScalarChange::Changed),
            "{key:?}: {:?}",
            h.state().1
        );
    }
}

#[test]
fn shared_scalar_slider_typed_noop_reports_no_canonical_change() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (d, changes): &mut (Draft, Vec<ScalarChange>)| {
                if let Some(outcome) = scalar_slider(ui, d, "osc1.pos", "Position") {
                    changes.push(outcome.canonical_change);
                }
            },
            (d, Vec::new()),
        );
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::SpinButton).click();
    h.run_steps(3);
    h.event(egui::Event::Text("0.5".into()));
    h.run_steps(3);
    assert_eq!(h.state().0.patch()["set"]["osc1.pos"], json!(0.5));
    assert!(
        h.state().1.contains(&ScalarChange::Unchanged),
        "{:?}",
        h.state().1
    );
    assert!(
        !h.state().1.contains(&ScalarChange::Changed),
        "{:?}",
        h.state().1
    );
}

#[test]
fn shared_scalar_slider_endpoint_steps_report_clamped_canonical_result() {
    for (initial, key, expected_change, expected_value) in [
        (0.995, egui::Key::ArrowRight, ScalarChange::Changed, 1.),
        (1., egui::Key::ArrowRight, ScalarChange::Unchanged, 1.),
        (0.005, egui::Key::ArrowLeft, ScalarChange::Changed, 0.),
        (0., egui::Key::ArrowLeft, ScalarChange::Unchanged, 0.),
    ] {
        let mut d = fixture();
        d.set("osc1.pos", json!(initial)).unwrap();
        let mut h = Harness::builder()
            .with_size(vec2(720., 160.))
            .with_context_setup(theme::install)
            .build_ui_state(
                |ui, (d, changes): &mut (Draft, Vec<ScalarChange>)| {
                    if let Some(outcome) = scalar_slider(ui, d, "osc1.pos", "Position") {
                        changes.push(outcome.canonical_change);
                    }
                },
                (d, Vec::new()),
            );
        h.run_steps(3);
        h.get_by_label("Position · osc1.pos").focus();
        h.run_steps(2);
        h.key_press(key);
        h.run_steps(3);
        assert_eq!(
            h.state().0.patch()["set"]["osc1.pos"],
            json!(expected_value)
        );
        assert!(
            h.state().1.contains(&expected_change),
            "{initial} {key:?}: {:?}",
            h.state().1
        );
    }
}

#[test]
fn shared_scalar_slider_pointer_interaction_focuses_rail_for_keys() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    let label = "Position · osc1.pos";
    h.get_by_label(label).click();
    h.run_steps(3);
    assert!(h.get_by_label(label).is_focused(), "{label}");
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.51));
}

#[test]
fn shared_scalar_slider_accesskit_set_value_reports_canonical_result() {
    for (role, label) in [
        (egui::accesskit::Role::Slider, "Position · osc1.pos"),
        (
            egui::accesskit::Role::SpinButton,
            "Position value · osc1.pos",
        ),
    ] {
        let d = fixture();
        let mut h = Harness::builder()
            .with_size(vec2(720., 160.))
            .with_context_setup(theme::install)
            .build_ui_state(
                |ui, (d, changes): &mut (Draft, Vec<ScalarChange>)| {
                    if let Some(outcome) = scalar_slider(ui, d, "osc1.pos", "Position") {
                        changes.push(outcome.canonical_change);
                    }
                },
                (d, Vec::new()),
            );
        h.run_steps(3);
        h.get_by_role_and_label(role, label)
            .set_value_accesskit(0.5);
        h.run_steps(3);
        assert!(
            h.state().1.contains(&ScalarChange::Unchanged),
            "{label}: {:?}",
            h.state().1
        );
        h.get_by_role_and_label(role, label)
            .set_value_accesskit(0.625);
        h.run_steps(3);
        assert_eq!(h.state().0.patch()["set"]["osc1.pos"], json!(0.625));
        assert!(
            h.state().1.contains(&ScalarChange::Changed),
            "{label}: {:?}",
            h.state().1
        );
    }
}

#[test]
fn shared_scalar_slider_fast_click_focuses_rail_for_keys() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    let label = "Position · osc1.pos";
    let pos = h.get_by_label(label).rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(1);
    assert!(h.get_by_label(label).is_focused(), "{label}");
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.51));
}

#[test]
fn shared_scalar_slider_modified_arrows_do_not_use_rail_geometry() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(720., 160.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, d: &mut Draft| {
                scalar_slider(ui, d, "osc1.pos", "Position");
            },
            d,
        );
    h.run_steps(3);
    h.get_by_label("Position · osc1.pos").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().patch()["set"]["osc1.pos"], json!(0.5));
}

fn oscillator_overview_harness() -> Harness<'static, (Editor, Draft)> {
    let waveform = [0., 0.8, 0.2, -0.7, -0.1];
    Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(
                    ui,
                    d,
                    Inputs {
                        waveform: &waveform,
                        ..Inputs::default()
                    },
                );
            },
            (Editor::default(), fixture()),
        )
}

fn oscillator_detail_harness() -> Harness<'static, (Editor, Draft)> {
    Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Oscillators,
                    ..Editor::default()
                },
                fixture(),
            ),
        )
}

#[test]
fn oscillator_unison_stepper_keyboard_exact_reset_and_accesskit_actions() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let label = "Unison · osc1.unison";
    h.get_by_label(label).focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(2));
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(2));
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(3));
    h.key_press(egui::Key::Home);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(1));

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("16".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(16));

    h.key_press(egui::Key::Home);
    h.run_steps(3);
    h.get_by_label(label).increment_accesskit();
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(2));
}

#[test]
fn oscillator_unison_stepper_click_zones_do_not_edit_value_text() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let label = "Unison · osc1.unison";
    let rect = h.get_by_label(label).rect();
    let click = |h: &mut Harness<'_, (Editor, Draft)>, pos: egui::Pos2| {
        for event in [
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ] {
            h.event(event);
        }
        h.run_steps(3);
    };
    click(&mut h, rect.center());
    assert!(h.state().1.patch()["set"].get("osc1.unison").is_none());
    click(&mut h, pos2(rect.center().x, rect.top() + 24.));
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(2));
    click(&mut h, pos2(rect.center().x, rect.top() + 24.));
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(3));
    click(&mut h, pos2(rect.center().x, rect.bottom() - 4.));
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(2));
    h.run_steps(20);
    click(&mut h, rect.center());
    click(&mut h, rect.center());
    assert_eq!(h.state().1.patch()["set"]["osc1.unison"], json!(1));
}

#[test]
fn oscillator_sections_expose_independent_state_frames_and_pitch_labels() {
    use crate::vm::forge::analysis::Frames;
    use rizz_dsp::forge::recipes;

    let basic = recipes::find("Basic").unwrap();
    let mut editor = Editor {
        page: Page::Oscillators,
        ..Editor::default()
    };
    editor.sound.frames = [Some(Frames::build(basic)), Some(Frames::build(basic))];
    let draft = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        json!({"version":1,"set":{
            "osc1.pos":0.75,"osc1.level":0.8,"osc1.detune":0.25,"osc1.curve":0.75,
            "osc2.pos":0.25,"osc2.level":0.2
        }}),
    )
    .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (editor, draft),
        );
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains("Basic · pos 0.750 · level 0.800 · unison 1")
            .count()
            == 1
    );
    assert!(
        h.query_all_by_label_contains("Basic · pos 0.250 · level 0.200 · unison 1")
            .count()
            == 1
    );
    let osc1 = h.state().0.sound.oscillator_sections[0]
        .as_ref()
        .map(|(_, _, _, view)| view)
        .unwrap();
    let osc2 = h.state().0.sound.oscillator_sections[1]
        .as_ref()
        .map(|(_, _, _, view)| view)
        .unwrap();
    assert_eq!(osc1.preview.position, 0.75);
    assert_eq!(osc2.preview.position, 0.25);
    assert_ne!(osc1.preview.samples, osc2.preview.samples);
    assert!(osc1.tuning_text.contains("detune 25.00 cents"));
    assert!(osc1.tuning_text.contains("curve 2.000 r"));
    assert_eq!(osc1.tuning_controls[1].unit, "cents");
    assert_eq!(osc1.tuning_controls[2].unit, "r");
}

#[test]
fn osc1_position_control_drag_commits_canonical_travel() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let rect = h.get_by_label("Position · osc1.pos").rect();
    let start = pos2(rect.center().x, rect.top() + 44.);
    let end = start + vec2(0., -18.);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    h.drop_at(end);
    h.run_steps(3);
    let value = h.state().1.plain("osc1.pos").unwrap();
    assert!((value - 0.6).abs() < 1e-5, "value: {value}");
}

#[test]
fn osc1_position_control_escape_cancels_drag_exactly() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let before = h.state().1.patch().clone();
    let rect = h.get_by_label("Position · osc1.pos").rect();
    let start = pos2(rect.center().x, rect.top() + 44.);
    let end = start + vec2(0., -18.);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    assert_ne!(
        h.state().1.patch()["set"]["osc1.pos"],
        before["set"]["osc1.pos"]
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.drop_at(end);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn osc1_position_control_focus_fine_reset_and_exact_entry() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let label = "Position · osc1.pos";
    h.get_by_label(label).focus();
    h.run_steps(2);
    assert!(h.get_by_label(label).is_focused());
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.501));

    h.key_press(egui::Key::Home);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.));

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("0.62".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.62));
}

#[test]
fn osc1_position_control_command_click_with_pointer_noise_opens_exact_entry() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let rect = h.get_by_label("Position · osc1.pos").rect();
    let start = pos2(rect.center().x, rect.top() + 44.);
    let end = start + vec2(1., 0.);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
    h.input_mut().events.extend([
        egui::Event::PointerMoved(start),
        egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::COMMAND,
        },
    ]);
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(end));
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::COMMAND,
    });
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("0.62".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.62));
}

#[test]
fn osc1_position_control_fine_toggle_mid_drag_does_not_jump() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let rect = h.get_by_label("Position · osc1.pos").rect();
    let start = pos2(rect.center().x, rect.top() + 44.);
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(start + vec2(18., 0.)));
    h.run_steps(2);
    let coarse = h.state().1.plain("osc1.pos").unwrap();
    assert!((coarse - 0.6).abs() < 1e-5, "coarse: {coarse}");

    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(start + vec2(36., 0.)));
    h.run_steps(2);
    let fine = h.state().1.plain("osc1.pos").unwrap();
    assert!(fine >= coarse, "{coarse} -> {fine}");
    assert!((fine - 0.61).abs() < 1e-5, "fine: {fine}");

    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(start + vec2(72., 0.)));
    h.run_steps(2);
    let resumed = h.state().1.plain("osc1.pos").unwrap();
    assert!((resumed - 0.81).abs() < 1e-5, "resumed: {resumed}");
    h.event(egui::Event::PointerButton {
        pos: start + vec2(72., 0.),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
}

#[test]
fn osc1_position_control_host_reserved_delete_does_not_reset() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let label = "Position · osc1.pos";
    h.get_by_label(label).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Delete);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.5));
    h.key_press(egui::Key::Delete);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.));
}

#[test]
fn osc1_position_control_accesskit_actions_edit_canonical_value() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let label = "Position · osc1.pos";
    h.get_by_label(label).increment_accesskit();
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.51));
    h.get_by_label(label).set_value_accesskit(0.625);
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["osc1.pos"], json!(0.625));
}

#[test]
fn oscillator_waveform_drag_edits_position() {
    let mut h = oscillator_overview_harness();
    h.run_steps(4);
    let before = h.state().1.plain("osc1.pos").unwrap();
    let rect = h.get_by_label("Oscillator 1 waveform preview").rect();
    let start = pos2(rect.left() + rect.width() * 0.5, rect.center().y);
    let end = start + vec2(rect.width() * 0.2, -12.);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    h.drop_at(end);
    h.run_steps(3);
    let after = h.state().1.plain("osc1.pos").unwrap();
    assert!(after > before, "{before} -> {after}");
    assert!((after - 0.7).abs() < 1e-5, "after: {after}");
    assert_eq!(h.state().1.last_touched(), Some("osc1.pos"));
}

#[test]
fn detailed_oscillator_waveform_drag_edits_only_that_position() {
    use crate::vm::forge::analysis::Frames;
    use rizz_dsp::forge::recipes;

    let mut editor = Editor {
        page: Page::Oscillators,
        ..Editor::default()
    };
    editor.sound.frames[0] = Some(Frames::build(recipes::find("Basic").unwrap()));
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (editor, fixture()),
        );
    h.run_steps(4);
    let rect = h.get_by_label("Oscillator 1 waveform preview").rect();
    let start = pos2(rect.left() + rect.width() * 0.5, rect.center().y);
    let end = start + vec2(rect.width() * 0.15, 0.);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    h.drop_at(end);
    h.run_steps(3);
    let after = h.state().1.plain("osc1.pos").unwrap();
    assert!((after - 0.65).abs() < 1e-5, "after: {after}");
    assert!(h.state().1.patch()["set"].get("osc2.pos").is_none());
}

#[test]
fn oscillator_waveform_drag_escape_restores_exact_representation() {
    let mut h = oscillator_overview_harness();
    h.run_steps(4);
    let before = h.state().1.patch().clone();
    let rect = h.get_by_label("Oscillator 1 waveform preview").rect();
    let start = pos2(rect.left() + rect.width() * 0.5, rect.center().y);
    let end = start + vec2(rect.width() * 0.16, 8.);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    assert_ne!(
        h.state().1.patch()["set"]["osc1.pos"],
        before["set"]["osc1.pos"]
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.drop_at(end);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn oscillator_waveform_touch_swipe_does_not_edit_or_capture_scroll() {
    let mut h = oscillator_overview_harness();
    h.run_steps(4);
    let before = h.state().1.patch().clone();
    let rect = h.get_by_label("Oscillator 1 waveform preview").rect();
    let start = pos2(rect.left() + rect.width() * 0.5, rect.center().y);
    let end = start + vec2(rect.width() * 0.04, rect.height() * 1.8);
    let touch = |phase, pos| egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(1),
        phase,
        pos,
        force: None,
    };
    h.input_mut().events.extend([
        touch(egui::TouchPhase::Start, start),
        egui::Event::PointerMoved(start),
        egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    assert!(
        h.get_by_label("Oscillator 1 waveform preview")
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Use the Position control")
    );
    h.input_mut().events.extend([
        touch(egui::TouchPhase::Move, end),
        egui::Event::PointerMoved(end),
    ]);
    h.run_steps(2);
    h.input_mut().events.extend([
        touch(egui::TouchPhase::End, end),
        egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerGone,
    ]);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn oscillator_waveform_drop_applies_release_position() {
    let mut h = oscillator_overview_harness();
    h.run_steps(4);
    let rect = h.get_by_label("Oscillator 1 waveform preview").rect();
    let start = pos2(rect.left() + rect.width() * 0.5, rect.center().y);
    let mid = start + vec2(rect.width() * 0.08, 0.);
    let end = start + vec2(rect.width() * 0.18, 0.);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(mid);
    h.run_steps(3);
    let mid_pos = h.state().1.plain("osc1.pos").unwrap();
    h.drop_at(end);
    h.run_steps(3);
    let end_pos = h.state().1.plain("osc1.pos").unwrap();
    assert!(end_pos > mid_pos, "{mid_pos} -> {end_pos}");
}

#[test]
fn oscillator_waveform_host_reserved_pointer_noise_does_not_edit() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let before = h.state().1.patch().clone();
    let rect = h.get_by_label("Oscillator 1 waveform preview").rect();
    let start = pos2(rect.left() + rect.width() * 0.5, rect.center().y);
    let end = start + vec2(rect.width() * 0.18, 0.);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::CTRL));
    h.input_mut().events.extend([
        egui::Event::PointerMoved(start),
        egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::CTRL,
        },
        egui::Event::PointerMoved(end),
        egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::CTRL,
        },
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn filter_response_drag_edits_cutoff_and_resonance() {
    let d = fixture();
    let before_cutoff = d.plain("filter1.cutoff").unwrap();
    let before_resonance = d.plain("filter1.resonance").unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), d),
        );
    h.run_steps(4);
    let rect = h.get_by_label("Filter 1 frequency response").rect();
    let start = rect.center();
    let end = start + vec2(rect.width() * 0.1, -rect.height() * 0.25);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    h.drop_at(end);
    h.run_steps(3);
    let after_cutoff = h.state().1.plain("filter1.cutoff").unwrap();
    let after_resonance = h.state().1.plain("filter1.resonance").unwrap();
    assert!(
        after_cutoff > before_cutoff,
        "{before_cutoff} -> {after_cutoff}"
    );
    assert!(
        after_resonance > before_resonance,
        "{before_resonance} -> {after_resonance}"
    );
    assert_eq!(h.state().1.last_touched(), Some("filter1.cutoff"));
}

#[test]
fn envelope_decay_drag_escape_restores_exact_representation() {
    let d = fixture();
    let before = d.patch().clone();
    let shape = crate::vm::forge::analysis::EnvelopeShape::read(&d, 1);
    let layout = crate::vm::forge::envelope::handle_layout(&shape)
        .into_iter()
        .find(|item| item.handle == EnvelopeHandle::DecayEnd)
        .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), d),
        );
    h.run_steps(4);
    let rect = h.get_by_label("Envelope 1 preview").rect();
    let start = pos2(
        rect.left() + rect.width() * layout.x,
        rect.bottom() - 5. - layout.level * (rect.height() - 10.),
    );
    let end = start + vec2(36., 24.);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    assert!(h.state().1.patch()["set"].get("env1.decay").is_some());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.drop_at(end);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn filter_response_drag_escape_restores_exact_representation() {
    let d = fixture();
    let before = d.patch().clone();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), d),
        );
    h.run_steps(4);
    let rect = h.get_by_label("Filter 1 frequency response").rect();
    let start = rect.center();
    let end = start + vec2(rect.width() * 0.08, -rect.height() * 0.2);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    assert!(h.state().1.patch()["set"]["filter1.cutoff"] != before["set"]["filter1.cutoff"]);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.drop_at(end);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn off_filter_response_does_not_drag() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), d),
        );
    h.run_steps(4);
    let rect = h.get_by_label("Filter 1 frequency response").rect();
    h.state_mut().1.set("filter1.mode", json!("off")).unwrap();
    h.run_steps(4);
    let before = h.state().1.patch().clone();
    assert!(
        h.get_by_label("Filter 1 frequency response")
            .accesskit_node()
            .description()
            .unwrap()
            .contains("unavailable while the filter is off")
    );
    let start = rect.center();
    let end = start + vec2(rect.width() * 0.1, -rect.height() * 0.25);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    h.drop_at(end);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn filter_response_drop_applies_release_position() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), d),
        );
    h.run_steps(4);
    let rect = h.get_by_label("Filter 1 frequency response").rect();
    let start = rect.center();
    let mid = start + vec2(rect.width() * 0.04, -rect.height() * 0.1);
    let end = start + vec2(rect.width() * 0.1, -rect.height() * 0.25);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(mid);
    h.run_steps(3);
    let mid_cutoff = h.state().1.plain("filter1.cutoff").unwrap();
    let mid_resonance = h.state().1.plain("filter1.resonance").unwrap();
    h.drop_at(end);
    h.run_steps(3);
    let end_cutoff = h.state().1.plain("filter1.cutoff").unwrap();
    let end_resonance = h.state().1.plain("filter1.resonance").unwrap();
    assert!(end_cutoff > mid_cutoff, "{mid_cutoff} -> {end_cutoff}");
    assert!(
        end_resonance > mid_resonance,
        "{mid_resonance} -> {end_resonance}"
    );
}

#[test]
fn filter_response_drop_ignores_post_release_pointer_motion() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), d),
        );
    h.run_steps(4);
    let rect = h.get_by_label("Filter 1 frequency response").rect();
    let start = rect.center();
    let end = start + vec2(rect.width() * 0.1, -rect.height() * 0.25);
    let post_release = end + vec2(rect.width() * 0.08, -rect.height() * 0.2);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    let released = h.state().1.patch().clone();
    h.input_mut().events.extend([
        egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerMoved(post_release),
    ]);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &released);
}

#[test]
fn filter_section_surfaces_mode_peak_feedback_and_scalar_controls() {
    let d = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        json!({"version":1,"set":{
            "filter1.mode":"low",
            "filter1.cutoff":0.5663233347786729,
            "filter1.resonance":1.0,
            "filter1.cascade":true
        }}),
    )
    .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (
                Editor {
                    page: Page::Filter,
                    ..Editor::default()
                },
                d,
            ),
        );
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains("low · cutoff 1.000 kHz · resonance 1.000 · cascade on")
            .count()
            > 0
    );
    assert!(
        h.query_all_by_label_contains(
            "Small-signal response peak +45.8 dB at 1.00 kHz · display clamps above +36 dB"
        )
        .count()
            > 0
    );
    assert_eq!(
        h.query_all_by_label_contains("Filter 1 frequency response")
            .count(),
        1
    );
    let gain_description = h
        .query_all_by_label_contains("Small-signal response peak +45.8 dB")
        .next()
        .unwrap()
        .accesskit_node()
        .description()
        .unwrap_or_default();
    assert!(
        gain_description.contains("not draggable"),
        "{gain_description}"
    );
    assert!(
        !gain_description.contains("Drag horizontally"),
        "{gain_description}"
    );
    assert!(
        h.query_all_by_label_contains("20 Hz – 20 kHz · ±36 dB · canonical small-signal")
            .count()
            > 0
    );
    assert_eq!(h.query_all_by_label("Cutoff · filter1.cutoff").count(), 1);
    assert_eq!(
        h.query_all_by_label("Resonance · filter1.resonance")
            .count(),
        1
    );
    let cutoff = h.get_by_label("Cutoff · filter1.cutoff").rect();
    assert!((cutoff.width() - 76.).abs() < 1., "{cutoff:?}");
}
