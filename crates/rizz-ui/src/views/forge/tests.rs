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
    let mut editor = Editor::default()
        .with_keybed(true)
        .with_audition_touch(true);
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
        (Page::Oscillators, "instrument"),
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

fn compare_harness() -> Harness<'static, (Editor, Draft)> {
    Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (editor, draft): &mut (Editor, Draft)| {
                editor.show(ui, draft, Inputs::default());
            },
            (Editor::default(), fixture()),
        )
}

#[test]
fn draft_compare_inspects_loaded_patch_and_restores_focus_without_mutation() {
    let mut h = compare_harness();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Compare loaded patch").count(), 0);

    h.state_mut().1.set_plain("filter1.cutoff", 8800.).unwrap();
    let before_patch = h.state().1.patch().clone();
    let before_revision = h.state().1.edit_revision();
    h.run_steps(3);
    h.get_by_label("Compare loaded patch").click();
    h.run_steps(4);

    let restore = h.get_by_label("Back to draft");
    assert!(restore.is_focused());
    assert!(h.query_all_by_label("filter1.cutoff").count() > 0);
    assert!(h.query_all_by_label("Compare loaded patch").count() == 0);
    assert_eq!(h.state().1.patch(), &before_patch);
    assert_eq!(h.state().1.edit_revision(), before_revision);
    assert!(h.state().1.dirty());

    restore.click();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Back to draft").count(), 0);
    assert!(h.get_by_label("Compare loaded patch").is_focused());
    assert_eq!(h.state().1.patch(), &before_patch);
    assert_eq!(h.state().1.edit_revision(), before_revision);
    assert!(h.state().1.dirty());
}

#[test]
fn forge_draft_compare_capture() {
    use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};

    let Some(path) = std::env::var_os("RIZZ_FORGE_COMPARE_CAPTURE") else {
        return;
    };
    let folder = std::path::PathBuf::from(path);
    assert!(folder.is_absolute());
    std::fs::create_dir(&folder).expect("choose a fresh capture directory");
    for (width, height, name) in [(1280., 720., "wide"), (420., 720., "compact")] {
        let mut draft = fixture();
        draft.set_plain("filter1.cutoff", 8800.).unwrap();
        draft.set_plain("filter1.resonance", 0.65).unwrap();
        let renderer = WgpuTestRenderer::from_render_state(create_render_state(
            default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        ));
        let mut h = Harness::builder()
            .with_size(vec2(width, height))
            .with_step_dt(1. / 60.)
            .with_context_setup(theme::install)
            .renderer(renderer)
            .build_ui_state(
                move |ui, (editor, draft): &mut (Editor, Draft)| {
                    editor.show(ui, draft, Inputs::default());
                },
                (Editor::default(), draft),
            );
        h.run_steps(4);
        h.get_by_label("Compare loaded patch").click();
        h.run_steps(4);
        let frame = h.render().expect("Forge draft compare snapshot");
        frame
            .save(folder.join(format!("draft-compare-{name}-{width}x{height}.png")))
            .unwrap();
    }
}

#[test]
fn draft_compare_open_scrolls_panel_into_view() {
    let mut h = Harness::builder()
        .with_size(vec2(420., 520.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (editor, draft): &mut (Editor, Draft)| {
                editor.show(ui, draft, Inputs::default());
            },
            (Editor::default(), fixture()),
        );
    h.state_mut().1.set_plain("filter1.cutoff", 8800.).unwrap();
    h.run_steps(3);
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos2(210., 300.)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0., -12.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(5);
    h.get_by_label("Compare loaded patch").click();
    h.run_steps(5);
    let restore = h.get_by_label("Back to draft").rect();
    assert!(
        restore.top() >= 0. && restore.bottom() <= 520.,
        "opening compare must reveal the restore control from a scrolled page: {restore:?}"
    );
}

#[test]
fn draft_compare_detail_rows_scroll_at_minimum_height() {
    let mut h = Harness::builder()
        .with_size(vec2(420., 520.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (editor, draft): &mut (Editor, Draft)| {
                editor.show(ui, draft, Inputs::default());
            },
            (Editor::default(), fixture()),
        );
    for key in [
        "filter1.cutoff",
        "filter2.cutoff",
        "osc1.pos",
        "osc2.pos",
        "osc1.level",
        "osc2.level",
        "glide.time",
        "env1.attack",
    ] {
        h.state_mut().1.set(key, json!(0.7)).unwrap();
    }
    h.run_steps(3);
    h.get_by_label("Compare loaded patch").click();
    h.run_steps(4);
    let before = h.get_by_label("env1.attack").rect();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos2(210., 300.)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0., -8.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(5);
    let after = h.get_by_label("env1.attack").rect();
    assert!(
        after.top() < before.top() - 100.,
        "compare rows must scroll within the page at minimum height: {before:?} {after:?}"
    );
}

#[test]
fn draft_compare_new_edit_exits_inspection_without_losing_it() {
    let mut h = compare_harness();
    h.state_mut().1.set_plain("filter1.cutoff", 8800.).unwrap();
    h.run_steps(3);
    h.get_by_label("Compare loaded patch").click();
    h.run_steps(3);
    h.get_by_label("Back to draft");

    h.state_mut()
        .1
        .set_plain("filter1.resonance", 0.65)
        .unwrap();
    let edited_patch = h.state().1.patch().clone();
    let edited_revision = h.state().1.edit_revision();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Back to draft").count(), 0);
    assert_eq!(h.query_all_by_label("Compare loaded patch").count(), 1);
    assert_eq!(h.state().1.patch(), &edited_patch);
    assert_eq!(h.state().1.edit_revision(), edited_revision);
    assert!(h.state().1.dirty());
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
    assert!(help.contains("sample clipping measurement unavailable"));
    assert!(help.contains("No patch inference is substituted"));
    let reset = h.get_by_label("Reset held measured output peak");
    assert!(reset.accesskit_node().is_disabled());
}

#[test]
fn peak_indicator_measured_hold_over_reset_and_full_scale_are_read_only() {
    let mut h = peak_harness(1280.);
    h.state_mut().2 = OutputLevelMeasurement::new(0.5, 0.25).ok();
    h.run_steps(3);
    let indicator = h.get_by_label(
        "Measured output peak indicator, sample within full scale, true peak measurement unavailable",
    );
    let initial_help = indicator.accesskit_node().description().unwrap();
    assert!(initial_help.contains("held sample peak -6.0 dBFS"));
    assert!(initial_help.contains("sample clipping idle since reset"));

    h.state_mut().2 = OutputLevelMeasurement::new(1.412_537_5, 0.25).ok();
    h.run_steps(2);
    h.state_mut().2 = OutputLevelMeasurement::new(0.25, 0.2).ok();
    h.run_steps(3);
    let indicator = h.get_by_label(
        "Measured output peak indicator, sample over full scale, true peak measurement unavailable",
    );
    let help = indicator.accesskit_node().description().unwrap();
    assert!(help.contains("current left -12.0 dBFS"));
    assert!(help.contains("held sample peak +3.0 dBFS"));
    assert!(help.contains("sample clipping held since reset"));
    assert!(help.contains("does not alter audio"));

    h.get_by_label("Reset held measured output peak").focus();
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let reset_indicator = h.get_by_label(
        "Measured output peak indicator, sample within full scale, true peak measurement unavailable",
    );
    assert!(
        reset_indicator
            .accesskit_node()
            .description()
            .unwrap()
            .contains("sample clipping idle since reset")
    );

    h.state_mut().2 = OutputLevelMeasurement::new(1., 1.).ok();
    h.run_steps(3);
    let full_scale = h.get_by_label(
        "Measured output peak indicator, sample at full scale, true peak measurement unavailable",
    );
    assert!(
        full_scale
            .accesskit_node()
            .description()
            .unwrap()
            .contains("sample clipping idle since reset")
    );
    assert!(h.state().1.patch()["set"].get("output").is_none());
}

#[test]
fn peak_indicator_true_peak_is_separate_from_sample_peak_and_missing_evidence() {
    let mut h = peak_harness(1280.);
    h.state_mut().2 = OutputLevelMeasurement::new_with_true_peak(0.75, 0.5, 1.023_292_9, 0.5).ok();
    h.run_steps(3);
    let indicator = h.get_by_label(
        "Measured output peak indicator, sample within full scale, true peak over full scale",
    );
    let help = indicator.accesskit_node().description().unwrap();
    assert!(help.contains("Sample peak status within full scale"));
    assert!(help.contains("sample clipping idle since reset"));
    assert!(help.contains("True peak current left +0.2 dBTP"));
    assert!(help.contains("True peak status over full scale"));

    h.state_mut().2 = OutputLevelMeasurement::new(0.5, 0.25).ok();
    h.run_steps(3);
    let help = h
        .get_by_label(
            "Measured output peak indicator, sample within full scale, true peak over full scale",
        )
        .accesskit_node()
        .description()
        .unwrap();
    assert!(help.contains("True peak current measurement is unavailable"));
    assert!(help.contains("held true peak +0.2 dBTP"));

    h.get_by_label("Reset held measured output peak").click();
    h.run_steps(3);
    let reset = h.get_by_label(
        "Measured output peak indicator, sample within full scale, true peak measurement unavailable",
    );
    assert!(
        reset
            .accesskit_node()
            .description()
            .unwrap()
            .contains("no intersample overload inference is substituted")
    );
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
    h.get_by_label(
        "Measured output peak indicator, sample over full scale, true peak measurement unavailable",
    );
}

#[test]
fn peak_indicator_compact_width_keeps_reset_accessible() {
    let mut h = peak_harness(360.);
    h.state_mut().2 = OutputLevelMeasurement::new(0.5, 0.25).ok();
    h.run_steps(3);
    h.get_by_label(
        "Measured output peak indicator, sample within full scale, true peak measurement unavailable",
    );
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

    let depth_control = h.get_by_label("Matrix slot 1 · Depth");
    assert_eq!(
        depth_control.value().as_deref(),
        Some("depth plus 0.320, same as preset depth")
    );
    let depth_comparison = h.get_by_label(
        "effective +0.320 · same as preset · range 87.71Hz–7.295kHz · bipolar · extents unclipped",
    );
    let depth_comparison_description = depth_comparison
        .accesskit_node()
        .description()
        .unwrap_or_default();
    assert!(
        depth_comparison_description.starts_with(
            "+0.320 · same as preset Static bipolar modulation range for filter1.cutoff: 87.71 Hz to 7.295 kHz around patch base 799.89 Hz, using accepted effective depth plus 0.320."
        ),
        "{depth_comparison_description}"
    );
    assert!(
        depth_comparison_description.contains("per-route worst-case bound"),
        "{depth_comparison_description}"
    );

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
    h.get_by_label("Matrix slot 1 · Depth").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(h.state().1.plain("matrix.1.depth").unwrap() > depth_before);
    assert!(h.state().1.patch()["set"].get("matrix.1.depth").is_some());
    assert_eq!(
        h.get_by_label("Matrix slot 1 · Depth").value().as_deref(),
        Some("effective depth plus 0.340, preset depth plus 0.320")
    );
    let edited_comparison = h.get_by_label(
        "effective +0.340 · preset +0.320 · range 0.160–0.840 · bipolar · extents unclipped",
    );
    let edited_comparison_description = edited_comparison
        .accesskit_node()
        .description()
        .unwrap_or_default();
    assert!(
        edited_comparison_description.starts_with(
            "effective +0.340 · preset +0.320 Static bipolar modulation range for osc1.pos: 0.160 to 0.840 around patch base 0.500, using accepted effective depth plus 0.340."
        ),
        "{edited_comparison_description}"
    );
    assert!(
        edited_comparison_description.contains("not live playback"),
        "{edited_comparison_description}"
    );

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

fn matrix_inspection_fixture() -> Draft {
    Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 14,
        },
        json!({
            "version":1,
            "set":{
                "matrix.1.depth":0.75,
                "matrix.5.depth":0.375,
            },
            "route":[
                {"slot":8,"source":"key","dest":"osc1.pos","depth":-0.2},
                {"slot":5,"source":"macro2","via":"macro1","dest":"filter1.cutoff","depth":-0.1},
                {"slot":1,"source":"lfo1","via":"env1","dest":"filter1.cutoff","depth":0.32},
            ]
        }),
    )
    .unwrap()
}

fn matrix_inspection_harness() -> Harness<'static, (Editor, Draft)> {
    Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (editor, draft): &mut (Editor, Draft)| {
                editor.show(ui, draft, Inputs::default());
            },
            (
                Editor {
                    page: Page::Mod,
                    ..Editor::default()
                },
                matrix_inspection_fixture(),
            ),
        )
}

#[test]
fn matrix_destination_inspection_jumps_without_reordering_or_mutating_routes() {
    let mut h = matrix_inspection_harness();
    h.run_steps(4);
    h.get_by_label(
        "Inspect by destination · 3 routes across 2 destinations · matrix order unchanged",
    );
    h.get_by_label("filter1.cutoff · 2 routes");
    h.get_by_label("osc1.pos · 1 route");
    h.get_by_label("row 2 · macro2 via macro1 · effective -0.250 · preset -0.100");
    let before_patch = h.state().1.patch().clone();
    let before_revision = h.state().1.edit_revision();

    h.get_by_label(
        "Matrix inspection · slot 5 · jump to canonical matrix row 2 for filter1.cutoff",
    )
    .click();
    h.run_steps(5);

    assert!(h.get_by_label("Matrix slot 5 · Source").is_focused());
    assert_eq!(h.state().1.patch(), &before_patch);
    assert_eq!(h.state().1.edit_revision(), before_revision);
    assert_eq!(
        h.state()
            .1
            .routes()
            .iter()
            .map(|route| route["slot"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![8, 5, 1]
    );
    assert_eq!(h.state().1.patch()["set"]["matrix.5.depth"], json!(0.375));
}

#[test]
fn forge_matrix_inspection_capture() {
    use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};

    let Some(path) = std::env::var_os("RIZZ_FORGE_MATRIX_INSPECTION_CAPTURE") else {
        return;
    };
    let folder = std::path::PathBuf::from(path);
    assert!(folder.is_absolute());
    std::fs::create_dir(&folder).expect("choose a fresh capture directory");
    for (width, height, name) in [(1280., 1100., "wide"), (420., 3000., "compact")] {
        let renderer = WgpuTestRenderer::from_render_state(create_render_state(
            default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        ));
        let mut h = Harness::builder()
            .with_size(vec2(width, height))
            .with_step_dt(1. / 60.)
            .with_context_setup(theme::install)
            .renderer(renderer)
            .build_ui_state(
                move |ui, (editor, draft): &mut (Editor, Draft)| {
                    editor.show(ui, draft, Inputs::default());
                },
                (
                    Editor {
                        page: Page::Mod,
                        ..Editor::default()
                    },
                    matrix_inspection_fixture(),
                ),
            );
        h.event(egui::Event::PointerGone);
        h.run_steps(10);
        let frame = h.render().expect("Forge matrix inspection snapshot");
        frame
            .save(folder.join(format!("matrix-inspection-{name}.png")))
            .unwrap();
        if name == "wide" {
            h.get_by_label(
                "Matrix inspection · slot 5 · jump to canonical matrix row 2 for filter1.cutoff",
            )
            .click();
            h.run_steps(5);
            let frame = h.render().expect("Forge matrix inspection jump snapshot");
            frame
                .save(folder.join("matrix-inspection-jump-focus-wide.png"))
                .unwrap();
        }
    }
}

#[test]
fn forge_lfo_shape_preview_capture() {
    use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};

    let Some(path) = std::env::var_os("RIZZ_FORGE_LFO_SHAPE_CAPTURE") else {
        return;
    };
    let folder = std::path::PathBuf::from(path);
    assert!(folder.is_absolute());
    std::fs::create_dir(&folder).expect("choose a fresh capture directory");
    for (width, height, name) in [(1280., 1100., "wide"), (420., 1400., "compact")] {
        let renderer = WgpuTestRenderer::from_render_state(create_render_state(
            default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        ));
        let mut h = Harness::builder()
            .with_size(vec2(width, height))
            .with_step_dt(1. / 60.)
            .with_context_setup(theme::install)
            .renderer(renderer)
            .build_ui_state(
                move |ui, (editor, draft): &mut (Editor, Draft)| {
                    editor.show(ui, draft, Inputs::default());
                },
                (
                    Editor {
                        page: Page::Mod,
                        ..Editor::default()
                    },
                    fixture(),
                ),
            );
        h.event(egui::Event::PointerGone);
        h.run_steps(10);
        let frame = h.render().expect("Forge LFO shape preview snapshot");
        frame
            .save(folder.join(format!("lfo-shape-preview-{name}.png")))
            .unwrap();
        if name == "wide" {
            h.get_by_label("Cycle shape for LFO 1").click();
            h.run_steps(5);
            let frame = h
                .render()
                .expect("Forge LFO shape preview mutation snapshot");
            frame
                .save(folder.join("lfo-shape-preview-triangle-wide.png"))
                .unwrap();
        }
        h.state_mut()
            .1
            .set("lfo1.sync", json!("free"))
            .expect("capture free-running LFO state");
        h.state_mut()
            .1
            .set_plain("lfo1.rate", 1920. / 420.)
            .expect("capture midpoint free LFO rate");
        h.run_steps(5);
        let frame = h
            .render()
            .expect("Forge nearest sync division preview snapshot");
        frame
            .save(folder.join(format!("lfo-sync-preview-tie-{name}.png")))
            .unwrap();
    }
}

#[test]
fn matrix_remove_recovers_keyboard_focus_without_losing_remaining_overrides() {
    let mut h = matrix_inspection_harness();
    h.run_steps(4);

    h.get_by_label("Matrix slot 5 · Remove route").focus();
    h.run_steps(2);
    assert!(h.get_by_label("Matrix slot 5 · Remove route").is_focused());
    h.key_press(egui::Key::Enter);
    h.run_steps(5);
    assert!(h.get_by_label("Matrix slot 8 · Source").is_focused());
    assert_eq!(
        h.state()
            .1
            .routes()
            .iter()
            .map(|route| route["slot"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 8]
    );
    assert!(h.state().1.patch()["set"].get("matrix.5.depth").is_none());
    assert_eq!(h.state().1.patch()["set"]["matrix.1.depth"], json!(0.75));
    assert_eq!(
        h.state()
            .1
            .routes()
            .iter()
            .find(|route| route["slot"] == json!(1))
            .map(|route| route["via"].clone()),
        Some(json!("env1"))
    );

    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: Some(egui::Key::Enter),
        pressed: true,
        repeat: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: Some(egui::Key::Enter),
        pressed: false,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().1.routes().len(), 2);

    h.get_by_label("Matrix slot 8 · Remove route").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(5);
    assert!(h.get_by_label("Matrix slot 1 · Source").is_focused());
    assert_eq!(h.state().1.routes().len(), 1);

    h.get_by_label("Matrix slot 1 · Remove route").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(5);
    assert!(h.get_by_label("Matrix slot 1 · Add route").is_focused());
    assert!(h.state().1.routes().is_empty());
    assert!(h.state().1.patch()["set"].get("matrix.1.depth").is_none());
}

#[test]
fn matrix_modulation_range_reference_exposes_clipped_and_inverted_states() {
    let target = Target {
        track: TrackId::new(),
        slot: DeviceId::new(),
        revision: 14,
    };
    for (patch, expected, fragments) in [
        (
            json!({"version":1,"set":{"filter1.cutoff":0.8,"matrix.1.depth":0.75},"route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.2}]}),
            "effective +0.500 · preset +0.200 · range 158.87Hz–20.000kHz · bipolar · upper clipped",
            vec![
                "accepted effective depth plus 0.500",
                "upper extent is clipped at the destination maximum",
                "per-route worst-case bound",
            ],
        ),
        (
            json!({"version":1,"set":{"filter1.cutoff":0.2,"matrix.1.depth":0.75},"route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.2}]}),
            "effective +0.500 · preset +0.200 · range 20.00Hz–2.518kHz · bipolar · lower clipped",
            vec![
                "accepted effective depth plus 0.500",
                "lower extent is clipped at the destination minimum",
                "not live playback",
            ],
        ),
        (
            json!({"version":1,"set":{"osc1.pos":0.5},"route":[{"slot":1,"source":"lfo1","dest":"osc1.pos","depth":-0.25}]}),
            "effective -0.250 · same as preset · range 0.250–0.750 · bipolar inverted · extents unclipped",
            vec![
                "The negative depth inverts modulation direction.",
                "lower extent is not clipped",
                "upper extent is not clipped",
            ],
        ),
    ] {
        let draft = Draft::new(target, patch).unwrap();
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
                    draft,
                ),
            );
        h.run_steps(4);
        let detail = h.get_by_label(expected);
        let description = detail.accesskit_node().description().unwrap_or_default();
        for fragment in fragments {
            assert!(
                description.contains(fragment),
                "{expected}: missing {fragment} in {description}"
            );
        }
    }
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
    let depth_control = h.get_by_label("Wobble Depth · matrix.1.depth");
    depth_control.focus();
    h.run_steps(2);
    let depth_before = h.state().1.plain("matrix.1.depth").unwrap();
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(h.state().1.plain("matrix.1.depth").unwrap() > depth_before);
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
        for text in [
            "lfo1.sync · 0.33→0.62 norm",
            "matrix.1.depth · 0.50→0.75 norm",
            "filter1.drive · 0.00→0.50 norm",
            "osc1.pos · 0.00→1.00 norm",
        ] {
            assert!(h.query_all_by_label(text).count() > 0, "{text}");
        }
        assert!(
            h.query_all_by_label(
                "Current target is outside this performance span; editing starts at the nearest endpoint"
            )
            .count()
                >= 2
        );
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
        assert_eq!(
            h.state().1.name(),
            "Wobble 1/8T",
            "dirty draft replacement requires confirmation"
        );
        h.get_by_label("Replace current sound").click();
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
        h.query_all_by_label_contains("osc1.pos ← lfo1 depth +0.240")
            .count()
            > 0
    );
    assert!(
        h.query_all_by_label_contains("filter1.cutoff ← lfo1 depth +0.270")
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
            "macro8 → osc2.pos depth +0.200, filter1.cutoff scaling lfo1 depth +0.270"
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
        h.query_all_by_label_contains("lfo1 → filter1.cutoff depth +0.270, osc1.pos depth +0.240")
            .count()
            > 0
    );
    assert_eq!(
        h.root()
            .children_recursive()
            .filter(|node| node.accesskit_node().label().as_deref()
                == Some("lfo1 waveform preview"))
            .count(),
        1
    );
}

fn mod_harness_with_editor(draft: Draft, editor: Editor) -> Harness<'static, (Editor, Draft)> {
    Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (editor, draft),
        )
}

fn mod_harness(draft: Draft) -> Harness<'static, (Editor, Draft)> {
    mod_harness_with_editor(
        draft,
        Editor {
            page: Page::Mod,
            ..Editor::default()
        },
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
    assert_eq!(
        h.root()
            .children_recursive()
            .filter(|node| node.accesskit_node().label().as_deref()
                == Some("lfo1 waveform preview"))
            .count(),
        1
    );
    let conversion = h
        .root()
        .children_recursive()
        .find(|node| {
            node.accesskit_node().label().as_deref() == Some("lfo1 rate conversion display")
        })
        .expect("lfo1 rate conversion display");
    assert_eq!(
        conversion.accesskit_node().description().as_deref(),
        Some(
            "Selected division 1/8T has a period of 320 ticks. At 120 BPM its base rate is 6.00 Hz; canonical fine 1.00 makes the effective rate 6.00 Hz. The transport is stopped. This conversion is presentation only and does not create a second clock."
        )
    );
    let periods = h
        .root()
        .children_recursive()
        .find(|node| node.accesskit_node().label().as_deref() == Some("lfo1 paired period display"))
        .expect("lfo1 paired period display");
    assert_eq!(
        periods.accesskit_node().value().as_deref(),
        Some("period 320 ticks · ≈166.7 ms · exact grid")
    );
    assert_eq!(
        periods.accesskit_node().description().as_deref(),
        Some(
            "Effective LFO period is 320 ticks, approximately 166.7 milliseconds, an exact musical ratio on the 960-PPQ grid. The canonical fine multiplier of 1.00 is included. The tick period comes from the selected division; the time period uses the host tempo of 120 BPM."
        )
    );
    let sync_preview = h
        .root()
        .children_recursive()
        .find(|node| {
            node.accesskit_node().label().as_deref() == Some("lfo1 nearest sync division preview")
        })
        .expect("lfo1 nearest sync division preview");
    assert_eq!(
        sync_preview.accesskit_node().value().as_deref(),
        Some("sync preview n/a · division active")
    );
    assert!(
        sync_preview
            .accesskit_node()
            .description()
            .is_some_and(|description| description.contains("already synchronized")
                && description.contains("does not modify the patch"))
    );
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
fn lfo_rate_conversion_uses_host_supplied_tempo_and_transport() {
    let mut editor = Editor {
        page: Page::Mod,
        ..Editor::default()
    };
    editor.set_lfo_rate_context(
        crate::vm::forge::lfo::LfoRateContext::new(
            60.,
            crate::vm::forge::lfo::LfoTransportState::Playing,
        )
        .unwrap(),
    );
    let mut h = mod_harness_with_editor(fixture(), editor);
    h.run_steps(4);
    let conversion = h
        .root()
        .children_recursive()
        .find(|node| {
            node.accesskit_node().label().as_deref() == Some("lfo1 rate conversion display")
        })
        .expect("lfo1 rate conversion display");
    assert_eq!(
        conversion.accesskit_node().value().as_deref(),
        Some("1/8T = 3.00 Hz at 60 BPM · transport playing")
    );
    let periods = h
        .root()
        .children_recursive()
        .find(|node| node.accesskit_node().label().as_deref() == Some("lfo1 paired period display"))
        .expect("lfo1 paired period display");
    assert_eq!(
        periods.accesskit_node().value().as_deref(),
        Some("period 320 ticks · ≈333.3 ms · exact grid")
    );
    assert!(
        periods
            .accesskit_node()
            .description()
            .is_some_and(|description| description.contains("host tempo of 60 BPM"))
    );
    let division = h.get_by_label("Cycle division for LFO 1");
    let help = division.accesskit_node().description().unwrap();
    assert!(help.contains("tempo of 60 BPM"));
    assert!(help.contains("transport playing"));
}

#[test]
fn lfo_rate_increment_buttons_edit_and_reverse_across_sync_modes() {
    let mut h = mod_harness(fixture());
    h.run_steps(4);

    let faster = h.get_by_label("Coarse rate increase LFO 1");
    assert_eq!(
        faster.accesskit_node().value().as_deref(),
        Some(
            "Current: synced division 1/8 triplet, 6.00 Hz. Tap target: synced division 1/16, 8.00 Hz."
        )
    );
    assert_eq!(h.state().1.value("lfo1.sync"), Some(json!("1/8T")));
    assert!(faster.accesskit_node().description().is_some_and(|help| {
        help.contains("Explicit bounds")
            && help.contains("ties retain canonical descriptor order")
            && help.contains("explicitly commits only the previewed target wire")
    }));
    faster.click();
    h.run_steps(4);
    assert_eq!(h.state().1.value("lfo1.sync"), Some(json!("1/16")));

    h.get_by_label("Coarse rate decrease LFO 1").click();
    h.run_steps(4);
    assert_eq!(h.state().1.value("lfo1.sync"), Some(json!("1/8T")));

    let original_fine = h.state().1.value("lfo1.fine");
    h.get_by_label("Fine multiplier increase LFO 1").click();
    h.run_steps(4);
    assert_ne!(h.state().1.value("lfo1.fine"), original_fine);
    h.get_by_label("Fine multiplier decrease LFO 1").click();
    h.run_steps(4);
    assert_eq!(h.state().1.value("lfo1.fine"), original_fine);

    h.state_mut().1.set("lfo1.sync", json!("free")).unwrap();
    h.run_steps(4);
    let free_increase = h.get_by_label("Coarse rate increase LFO 1");
    assert_eq!(
        free_increase.accesskit_node().value().as_deref(),
        Some("Current: 1.00 Hz. Tap target: 1.09 Hz.")
    );
    let original_rate = h.state().1.value("lfo1.rate");
    free_increase.click();
    h.run_steps(4);
    assert_ne!(h.state().1.value("lfo1.rate"), original_rate);
    h.get_by_label("Coarse rate decrease LFO 1").click();
    h.run_steps(4);
    assert_eq!(h.state().1.value("lfo1.rate"), original_rate);
}

#[test]
fn lfo_compact_shape_cycle_previews_next_choice_and_speaks_free_sync_state() {
    let mut h = mod_harness(fixture());
    h.run_steps(4);

    let shape = h.get_by_label("Cycle shape for LFO 1");
    assert_eq!(
        shape.accesskit_node().value().as_deref(),
        Some("Current: sine modulation shape. Next: triangle modulation shape.")
    );
    let shape_help = shape.accesskit_node().description().unwrap();
    assert!(shape_help.contains("previews the next enabled value before activation"));
    assert!(shape_help.contains("disabled candidates are skipped and are never written"));

    let division = h.get_by_label("Cycle division for LFO 1");
    assert_eq!(
        division.accesskit_node().value().as_deref(),
        Some("Current: synced division 1/8 triplet, 6.00 Hz. Next: synced division 1/16, 8.00 Hz.")
    );
    let preview = h
        .root()
        .children_recursive()
        .find(|node| node.accesskit_node().label().as_deref() == Some("lfo1 waveform preview"))
        .expect("lfo1 waveform preview");
    assert_eq!(
        preview.accesskit_node().value().as_deref(),
        Some(
            "LFO 1: sine modulation shape; synced division 1/8 triplet, 6.00 Hz. Preview spans 8 cycles over 2560 ticks at 120 BPM."
        )
    );

    h.get_by_label("Cycle shape for LFO 1").click();
    h.run_steps(4);
    assert_eq!(
        h.query_all_by_label_contains("triangle · 1/8T · transport · On")
            .count(),
        1
    );
    assert_eq!(
        h.get_by_label("Cycle shape for LFO 1")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("Current: triangle modulation shape. Next: saw up modulation shape.")
    );
    assert_eq!(
        h.get_by_label(
            "LFO 1: triangle modulation shape; synced division 1/8 triplet, 6.00 Hz. Preview spans 8 cycles over 2560 ticks at 120 BPM."
        )
        .accesskit_node()
        .value()
        .as_deref(),
        Some(
            "LFO 1: triangle modulation shape; synced division 1/8 triplet, 6.00 Hz. Preview spans 8 cycles over 2560 ticks at 120 BPM."
        )
    );

    h.state_mut().1.set("lfo1.sync", json!("free")).unwrap();
    h.run_steps(4);
    assert_eq!(
        h.get_by_label("Cycle division for LFO 1")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("Current: free-running rate. Next: synced division 1/1, 0.50 Hz.")
    );
    assert_eq!(
        h.get_by_label(
            "LFO 1: triangle modulation shape; free-running rate 1.00 Hz. Preview spans 4 cycles over 7680 ticks at 120 BPM."
        )
        .accesskit_node()
        .value()
        .as_deref(),
        Some(
            "LFO 1: triangle modulation shape; free-running rate 1.00 Hz. Preview spans 4 cycles over 7680 ticks at 120 BPM."
        )
    );
}

#[test]
fn lfo_compact_cycle_skips_canonically_disabled_free_choice() {
    let mut draft = fixture();
    draft.set("lfo1.sync", json!("1/64T")).unwrap();
    draft
        .pattern(
            "lfo1.pattern",
            Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":"1/4"}]})),
        )
        .unwrap();
    let before = draft.patch().clone();
    let mut h = mod_harness(draft);
    h.run_steps(4);

    let division = h.get_by_label("Cycle division for LFO 1");
    assert_eq!(
        division.accesskit_node().value().as_deref(),
        Some(
            "Current: synced division 1/64 triplet, 48.00 Hz. Next: synced division 1/1, 0.50 Hz."
        )
    );
    division.click();
    h.run_steps(4);
    assert_eq!(h.state().1.value("lfo1.sync"), Some(json!("1/1")));
    assert_eq!(
        h.state().1.patch()["set"]["lfo1.pattern"],
        before["set"]["lfo1.pattern"]
    );

    let coarse = h.get_by_label("Coarse rate increase LFO 1");
    assert!(coarse.accesskit_node().is_disabled());
    assert!(
        coarse
            .accesskit_node()
            .value()
            .is_some_and(|value| value.contains("rate pattern owns the step timing"))
    );
    coarse.click();
    h.run_steps(4);
    assert_eq!(h.state().1.value("lfo1.sync"), Some(json!("1/1")));
    assert!(
        !h.get_by_label("Fine multiplier increase LFO 1")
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
    let conversion = h
        .root()
        .children_recursive()
        .find(|node| {
            node.accesskit_node().label().as_deref() == Some("lfo1 rate conversion display")
        })
        .expect("lfo1 rate conversion display");
    assert_eq!(
        conversion.accesskit_node().description().as_deref(),
        Some(
            "Free rate is 2.00 Hz before the canonical fine multiplier of 1.00, giving an effective rate of 2.00 Hz. Free rate is tempo independent."
        )
    );
    let periods = h
        .root()
        .children_recursive()
        .find(|node| node.accesskit_node().label().as_deref() == Some("lfo1 paired period display"))
        .expect("lfo1 paired period display");
    assert_eq!(
        periods.accesskit_node().value().as_deref(),
        Some("period 960 ticks · 500 ms · exact at tempo")
    );
    assert!(
        periods
            .accesskit_node()
            .description()
            .is_some_and(|description| {
                description.contains("an exact ratio at the current host tempo")
                    && description.contains("without becoming tempo locked")
            })
    );
    let sync_preview = h
        .root()
        .children_recursive()
        .find(|node| {
            node.accesskit_node().label().as_deref() == Some("lfo1 nearest sync division preview")
        })
        .expect("free nearest sync division preview");
    assert_eq!(
        sync_preview.accesskit_node().value().as_deref(),
        Some("nearest sync 1/4 · exact")
    );
    assert!(
        sync_preview
            .accesskit_node()
            .description()
            .is_some_and(|description| description.contains("exactly matches")
                && description.contains("read-only")
                && description.contains("does not modify the patch"))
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
fn lfo_nearest_sync_preview_reports_deterministic_tie_without_mutation() {
    let mut draft = fixture();
    draft.set("lfo1.global", json!(false)).unwrap();
    draft.set("lfo1.sync", json!("free")).unwrap();
    draft.set_plain("lfo1.rate", 1920. / 420.).unwrap();
    let opening_patch = draft.patch().clone();
    let mut h = mod_harness(draft);
    h.run_steps(4);

    let preview = h
        .root()
        .children_recursive()
        .find(|node| {
            node.accesskit_node().label().as_deref() == Some("lfo1 nearest sync division preview")
        })
        .expect("tie nearest sync division preview");
    assert_eq!(
        preview.accesskit_node().value().as_deref(),
        Some("nearest sync 1/8 · +31.25 ms slower · tie→longer")
    );
    assert!(
        preview
            .accesskit_node()
            .description()
            .is_some_and(|description| description
                .contains("signed timing error is plus 31.25 milliseconds")
                && description.contains("deterministic tie selects the longer/slower division")
                && description.contains("does not modify the patch"))
    );
    assert_eq!(h.state().1.patch(), &opening_patch);
}

#[test]
fn lfo_period_pair_distinguishes_approximate_and_pattern_unavailable() {
    let mut approximate = fixture();
    approximate.set_plain("lfo1.fine", 1.3).unwrap();
    let mut h = mod_harness(approximate);
    h.run_steps(4);
    let periods = h
        .root()
        .children_recursive()
        .find(|node| node.accesskit_node().label().as_deref() == Some("lfo1 paired period display"))
        .expect("approximate paired period display");
    assert_eq!(
        periods.accesskit_node().value().as_deref(),
        Some("period ≈246.15 ticks · ≈128.2 ms · approximate grid")
    );
    assert!(
        periods
            .accesskit_node()
            .description()
            .is_some_and(|description| {
                description.contains("approximately 246.15 ticks")
                    && description.contains("an approximate musical ratio")
            })
    );

    let mut patterned = fixture();
    patterned
        .pattern(
            "lfo1.pattern",
            Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":"1/8"}]})),
        )
        .unwrap();
    let mut h = mod_harness(patterned);
    h.run_steps(4);
    let periods = h
        .root()
        .children_recursive()
        .find(|node| node.accesskit_node().label().as_deref() == Some("lfo1 paired period display"))
        .expect("unavailable paired period display");
    assert_eq!(
        periods.accesskit_node().value().as_deref(),
        Some("period unavailable · rate pattern active")
    );
    assert!(
        periods
            .accesskit_node()
            .description()
            .is_some_and(|description| description.contains("unavailable rather than approximated"))
    );
    let sync_preview = h
        .root()
        .children_recursive()
        .find(|node| {
            node.accesskit_node().label().as_deref() == Some("lfo1 nearest sync division preview")
        })
        .expect("pattern nearest sync division preview");
    assert_eq!(
        sync_preview.accesskit_node().value().as_deref(),
        Some("sync preview n/a · rate pattern active")
    );
    assert!(
        sync_preview
            .accesskit_node()
            .description()
            .is_some_and(|description| description.contains("rate pattern owns step timing"))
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

fn voice_click_at(h: &mut Harness<'_, (Editor, Draft)>, pos: egui::Pos2) {
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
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
fn inactive_voice_polyphony_rejects_reference_mutation_inputs() {
    let mut draft = fixture();
    draft.set("mode", json!("mono")).unwrap();
    draft.set("polyphony", json!(5)).unwrap();
    let opening = draft.patch().clone();
    let mut h = voice_harness_with_draft(draft, 1280., 900.);
    h.run_steps(4);
    let label = "Polyphony · polyphony";
    let node = h.get_by_label(label);
    assert!(node.accesskit_node().is_disabled());
    let rect = node.rect();
    let body_top = rect.top() + 20.;

    for pos in [
        pos2(rect.center().x, body_top + 4.),
        pos2(rect.center().x, rect.bottom() - 4.),
    ] {
        voice_click_at(&mut h, pos);
        assert_eq!(h.state().1.patch(), &opening, "click at {pos:?} mutated");
    }

    let center = rect.center();
    voice_click_at(&mut h, center);
    voice_click_at(&mut h, center);
    assert_eq!(h.state().1.patch(), &opening, "double-click reset mutated");

    h.input_mut().events.extend([
        egui::Event::PointerMoved(center),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0., 3.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &opening, "wheel mutated");

    h.get_by_label(label).focus();
    h.run_steps(2);
    for key in [
        egui::Key::ArrowRight,
        egui::Key::ArrowUp,
        egui::Key::ArrowLeft,
        egui::Key::ArrowDown,
        egui::Key::PageUp,
        egui::Key::PageDown,
        egui::Key::Delete,
        egui::Key::Enter,
    ] {
        h.key_press(key);
        h.run_steps(2);
        assert_eq!(h.state().1.patch(), &opening, "{key:?} mutated");
    }

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &opening, "command exact entry mutated");

    h.get_by_label(label).increment_accesskit();
    h.get_by_label(label).decrement_accesskit();
    h.get_by_label(label).set_value_accesskit(0.75);
    h.run_steps(3);
    assert_eq!(
        h.state().1.patch(),
        &opening,
        "accessibility value writes mutated"
    );
}

#[test]
fn inactive_voice_glide_choices_stay_closed_and_positive_modulation_remains_editable() {
    let mut h = voice_harness_with_draft(fixture(), 1280., 900.);
    h.run_steps(4);
    let opening = h.state().1.patch().clone();
    for (label, menu_item) in [
        ("Glide trigger · glide.trigger", "Legato only"),
        ("Glide type · glide.type", "Constant rate"),
    ] {
        let node = h.get_by_label(label);
        assert!(node.accesskit_node().is_disabled());
        node.click();
        h.run_steps(3);
        assert_eq!(h.state().1.patch(), &opening, "{label} click mutated");
        assert_eq!(
            h.query_all_by_label(menu_item).count(),
            0,
            "{label} opened while inactive"
        );
        h.get_by_label(label).click_accesskit();
        h.run_steps(3);
        assert_eq!(
            h.state().1.patch(),
            &opening,
            "{label} AccessKit activation mutated"
        );
    }

    let base = fixture();
    let mut positive_patch = base.patch().clone();
    positive_patch["route"].as_array_mut().unwrap().push(json!({
        "slot": 2,
        "source": "constant",
        "dest": "glide.time",
        "depth": 0.2
    }));
    let positive = Draft::new(base.target(), positive_patch).unwrap();
    let mut h = voice_harness_with_draft(positive, 1280., 900.);
    h.run_steps(4);
    assert_eq!(h.state().1.value("glide.time"), Some(json!(0.)));
    let trigger = h.get_by_label("Glide trigger · glide.trigger");
    assert!(!trigger.accesskit_node().is_disabled());
    trigger.click();
    h.run_steps(3);
    h.get_by_label("Legato only").click();
    h.run_steps(3);
    assert_eq!(h.state().1.patch()["set"]["glide.trigger"], json!("legato"));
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
    assert_eq!(
        h.root()
            .children_recursive()
            .filter(|node| node.accesskit_node().label().as_deref()
                == Some("lfo1 waveform preview"))
            .count(),
        1
    );
}

#[test]
fn detailed_sound_pages_show_contextual_destination_feedback() {
    let factory = rizz_dsp::forge::presets::find("Deep Diction").unwrap();
    for (page, feedback) in [
        (Page::Oscillators, "osc1.pos ← lfo1 depth +0.240"),
        (Page::Filter, "filter1.cutoff ← lfo1 depth +0.270"),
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
        h.query_all_by_label_contains("glide.time ← lfo1 depth +0.200")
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
fn oscillator_stack_display_is_accessible_and_follows_expanded_and_compact_geometry() {
    let mut wide = Harness::builder()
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
    wide.run_steps(4);
    let position = wide.get_by_label("Position · osc1.pos").rect();
    let stack = wide
        .get_by_label("Oscillator 1 unison stack display")
        .rect();
    assert!(
        stack.left() > position.right()
            && stack.top() < position.bottom()
            && stack.bottom() > position.top(),
        "expanded stack should share the primary control row: {position:?} / {stack:?}"
    );
    wide.state_mut().1.set("osc1.unison", json!(4)).unwrap();
    wide.state_mut().1.set_plain("osc1.detune", 20.).unwrap();
    wide.state_mut().1.set_plain("osc1.spread", 1.).unwrap();
    wide.run_steps(4);
    assert_eq!(
        wide.query_all_by_label("Oscillator 1 unison stack display")
            .count(),
        1
    );

    let mut compact = Harness::builder()
        .with_size(vec2(500., 900.))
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
    compact.run_steps(4);
    let random = compact.get_by_label("Random · osc1.random").rect();
    let stack = compact
        .get_by_label("Oscillator 1 unison stack display")
        .rect();
    assert!(
        stack.top() >= random.bottom() - 1.,
        "compact stack should sit below the wrapped tuning controls: {random:?} / {stack:?}"
    );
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
    assert!(add.width() <= 97., "{add:?}");
}

#[test]
fn expanded_matrix_depth_comparison_keeps_remove_on_the_route_row() {
    let mut h = Harness::builder()
        .with_size(vec2(1100., 720.))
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
    let depth = h.get_by_label("Matrix slot 1 · Depth").rect();
    let comparison = h
        .get_by_label(
            "effective +0.320 · same as preset · range 87.71Hz–7.295kHz · bipolar · extents unclipped",
        )
        .rect();
    let remove = h.get_by_label("Matrix slot 1 · Remove route").rect();
    assert!(
        comparison.top() < depth.bottom(),
        "{comparison:?} {depth:?}"
    );
    assert!(remove.top() < depth.bottom(), "{remove:?} {depth:?}");
    assert!(remove.right() <= 1100., "{remove:?}");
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
        "Envelope 1 time ruler",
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

    let ruler = h.get_by_label("Envelope 1 time ruler").accesskit_node();
    assert!(
        ruler
            .description()
            .is_some_and(|description| description.contains("Elapsed milliseconds"))
    );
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
fn envelope_time_ruler_survives_compact_and_expanded_resize() {
    for width in [420., 700.] {
        let mut h = Harness::builder()
            .with_size(vec2(width, 1100.))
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
        let ruler = h.get_by_label("Envelope 1 time ruler").accesskit_node();
        assert!(
            ruler
                .description()
                .is_some_and(|description| description.contains("note on at 0 ms")
                    && description.contains("release end at 655 ms")),
            "width {width}: {:?}",
            ruler.description()
        );
        assert!(h.get_by_label("Envelope 1 preview").rect().width() > 200.);
    }
}

#[test]
fn auxiliary_envelopes_select_independent_targets_and_reset_only_current_envelope() {
    let mut draft = fixture();
    draft.set_plain("env1.attack", 0.75).unwrap();
    draft.set_plain("env2.attack", 0.5).unwrap();
    draft.set_plain("env2.sustain", 0.4).unwrap();
    draft.set_plain("env3.release", 2.0).unwrap();
    draft
        .route(
            2,
            Some(json!({"slot":2,"source":"env2","dest":"osc1.pos","depth":0.35})),
        )
        .unwrap();
    draft
        .route(
            3,
            Some(json!({"slot":3,"source":"lfo1","via":"env2","dest":"filter1.cutoff","depth":-0.25})),
        )
        .unwrap();
    draft
        .route(
            4,
            Some(json!({"slot":4,"source":"env3","dest":"osc2.level","depth":0.2})),
        )
        .unwrap();
    draft.set_plain("matrix.3.depth", -0.5).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(420., 1560.))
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
    h.run_steps(5);

    h.get_by_label("Select Envelope 2").click();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Attack · env2.attack").count(), 1);
    assert_eq!(h.query_all_by_label_contains("env2 → osc1.pos").count(), 1);
    assert_eq!(
        h.query_all_by_label_contains("env2 scales lfo1 → filter1.cutoff")
            .count(),
        1
    );
    assert!(
        !h.get_by_label("Reset Envelope 2")
            .accesskit_node()
            .is_disabled()
    );

    h.get_by_label("Select Envelope 3").click();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Attack · env3.attack").count(), 1);
    assert_eq!(h.query_all_by_label("Attack · env2.attack").count(), 0);
    assert_eq!(
        h.query_all_by_label_contains("env3 → osc2.level").count(),
        1
    );

    h.get_by_label("Select Envelope 2").click();
    h.run_steps(3);
    h.get_by_label("Reset Envelope 2").click();
    h.run_steps(3);
    assert!(
        (h.state().1.plain("env2.attack").unwrap() - 0.005).abs() < 1e-6,
        "env2 attack after reset: {:?}",
        h.state().1.plain("env2.attack")
    );
    assert!((h.state().1.plain("env2.sustain").unwrap() - 0.8).abs() < 1e-6);
    assert!((h.state().1.plain("env1.attack").unwrap() - 0.75).abs() < 1e-6);
    assert!((h.state().1.plain("env3.release").unwrap() - 2.0).abs() < 1e-6);
    assert_eq!(h.state().1.patch()["route"].as_array().unwrap().len(), 4);
    assert!(h.state().1.patch()["set"].get("matrix.3.depth").is_some());
    assert!(
        h.get_by_label("Reset Envelope 2")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn performance_macro_strip_exposes_mapping_ranges_unmapped_state_and_canonical_edits() {
    let mut draft = fixture();
    draft.set("macro1", json!(0.625)).unwrap();
    draft.set("osc1.pos", json!(0.25)).unwrap();
    draft
        .route(
            2,
            Some(json!({"slot":2,"source":"macro1","dest":"osc1.pos","depth":-0.2})),
        )
        .unwrap();
    draft
        .route(
            3,
            Some(json!({"slot":3,"source":"macro2","via":"env1","dest":"filter1.cutoff","depth":0.5})),
        )
        .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);

    let macro1 = h.get_by_label("Macro 1 · macro1");
    let help = macro1.accesskit_node().description().unwrap();
    assert!(help.contains("osc1.pos"), "{help}");
    assert!(help.contains("0.25→0.05"), "{help}");
    assert!(help.contains("isolated contribution"), "{help}");
    let macro2 = h.get_by_label("Macro 2 · macro2");
    let macro2_help = macro2.accesskit_node().description().unwrap();
    assert!(macro2_help.contains("via env1"), "{macro2_help}");
    assert!(macro2_help.contains("0.53→0.53–1.00"), "{macro2_help}");
    let macro3_help = h
        .get_by_label("Macro 3 · macro3")
        .accesskit_node()
        .description()
        .unwrap();
    assert!(macro3_help.contains("Unmapped"), "{macro3_help}");
    assert!(
        macro3_help.contains("no audible destination"),
        "{macro3_help}"
    );

    macro1.click();
    h.run_steps(2);
    assert!(h.get_by_label("Macro 1 · macro1").is_focused());
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(
        (h.state().1.patch()["set"]["macro1"].as_f64().unwrap() - 0.635).abs() < 1e-9,
        "macro1 wire {}",
        h.state().1.patch()["set"]["macro1"]
    );
}

#[test]
fn macro_strip_exact_entry_is_visible_retryable_and_cancellable() {
    let mut draft = fixture();
    draft.set("macro1", json!(0.625)).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 1100.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.show(ui, d, Inputs::default());
            },
            (Editor::default(), draft),
        );
    h.run_steps(4);
    let label = "Macro 1 · macro1";
    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("not a number".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((h.state().1.patch()["set"]["macro1"].as_f64().unwrap() - 0.625).abs() < 1e-9);
    assert_eq!(
        h.query_all_by_label("Enter a number for macro1").count(),
        1,
        "malformed macro exact entry remains retryable"
    );

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("0.75".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((h.state().1.patch()["set"]["macro1"].as_f64().unwrap() - 0.75).abs() < 1e-9);

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("0.9".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!((h.state().1.patch()["set"]["macro1"].as_f64().unwrap() - 0.75).abs() < 1e-9);
    assert_eq!(h.query_all_by_label("Enter a number for macro1").count(), 0);
}

#[test]
fn lfo_period_exact_entry_commits_free_rate_and_rejects_invalid_suffix() {
    let mut draft = fixture();
    draft.set("lfo1.sync", json!("free")).unwrap();
    let mut h = mod_harness(draft);
    h.run_steps(4);
    let label = "Free rate · lfo1.rate";

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("500 ms".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(
        (h.state().1.plain("lfo1.rate").unwrap() - 2.).abs() < 1e-9,
        "500 ms should commit reciprocal 2 Hz; got {:?}",
        h.state().1.plain("lfo1.rate")
    );

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("500 msec".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(
        (h.state().1.plain("lfo1.rate").unwrap() - 2.).abs() < 1e-9,
        "invalid suffix mutated the patch"
    );
    assert_eq!(
        h.query_all_by_label("Enter a number for lfo1.rate").count(),
        1,
        "invalid suffix should remain visible as retryable exact-entry feedback"
    );

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("2 s".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(
        (h.state().1.plain("lfo1.rate").unwrap() - 0.5).abs() < 1e-9,
        "2 s should commit reciprocal 0.5 Hz; got {:?}",
        h.state().1.plain("lfo1.rate")
    );
    assert_eq!(
        h.query_all_by_label("Enter a number for lfo1.rate").count(),
        0
    );
}

#[test]
fn lfo_sync_to_free_requires_host_supplied_tempo_before_conversion() {
    let mut h = mod_harness(fixture());
    h.run_steps(4);
    let opening = h.state().1.patch().clone();
    let opening_revision = h.state().1.edit_revision();
    let preview = h.get_by_label("lfo1 synchronized-to-free conversion preview");
    assert!(preview.accesskit_node().is_disabled());
    assert!(
        preview
            .accesskit_node()
            .value()
            .is_some_and(|value| value.contains("tempo is unavailable"))
    );
    preview.click();
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(h.state().1.edit_revision(), opening_revision);
}

#[test]
fn lfo_sync_to_free_preview_commits_one_atomic_period_preserving_edit() {
    let mut editor = Editor {
        page: Page::Mod,
        ..Editor::default()
    };
    editor.set_lfo_rate_context(
        crate::vm::forge::lfo::LfoRateContext::new(
            120.,
            crate::vm::forge::lfo::LfoTransportState::Stopped,
        )
        .unwrap(),
    );
    let mut h = mod_harness_with_editor(fixture(), editor);
    h.run_steps(4);
    let opening = h.state().1.patch().clone();
    let opening_revision = h.state().1.edit_revision();

    let preview = h.get_by_label("lfo1 synchronized-to-free conversion preview");
    assert!(
        preview
            .accesskit_node()
            .value()
            .is_some_and(|value| value.contains("1/8T") && value.contains("6.00 Hz"))
    );
    preview.click();
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(h.state().1.edit_revision(), opening_revision);

    let commit = h.get_by_label("lfo1 synchronized-to-free conversion commit");
    assert!(
        commit
            .accesskit_node()
            .value()
            .is_some_and(|value| value.contains("preserving an effective period"))
    );
    commit.click();
    h.run_steps(4);
    assert_eq!(h.state().1.value("lfo1.sync"), Some(json!("free")));
    assert!(
        (h.state().1.plain("lfo1.rate").unwrap() - 6.).abs() < 1e-8,
        "1/8T at 120 BPM should convert to 6 Hz; got {:?}",
        h.state().1.plain("lfo1.rate")
    );
    assert_eq!(
        h.state().1.edit_revision(),
        opening_revision.wrapping_add(1),
        "sync and rate must commit in one draft revision"
    );
}

#[test]
fn lfo_sync_to_free_rejects_changed_tempo_cancel_and_overflow_before_write() {
    let mut editor = Editor {
        page: Page::Mod,
        ..Editor::default()
    };
    editor.set_lfo_rate_context(
        crate::vm::forge::lfo::LfoRateContext::new(
            120.,
            crate::vm::forge::lfo::LfoTransportState::Stopped,
        )
        .unwrap(),
    );
    let mut h = mod_harness_with_editor(fixture(), editor);
    h.run_steps(4);
    let opening = h.state().1.patch().clone();
    let opening_revision = h.state().1.edit_revision();
    h.get_by_label("lfo1 synchronized-to-free conversion preview")
        .click();
    h.run_steps(4);
    h.state_mut().0.set_lfo_rate_context(
        crate::vm::forge::lfo::LfoRateContext::new(
            121.,
            crate::vm::forge::lfo::LfoTransportState::Stopped,
        )
        .unwrap(),
    );
    h.run_steps(4);
    let commit = h.get_by_label("lfo1 synchronized-to-free conversion commit");
    assert!(commit.accesskit_node().is_disabled());
    assert!(
        commit
            .accesskit_node()
            .value()
            .is_some_and(|value| value.contains("host tempo changed"))
    );
    commit.click();
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(h.state().1.edit_revision(), opening_revision);

    h.get_by_label("lfo1 cancel synchronized-to-free conversion")
        .click();
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(h.state().1.edit_revision(), opening_revision);

    h.state_mut().0.set_lfo_rate_context(
        crate::vm::forge::lfo::LfoRateContext::new(
            120.,
            crate::vm::forge::lfo::LfoTransportState::Stopped,
        )
        .unwrap(),
    );
    h.state_mut().1.set("lfo1.sync", json!("1/64T")).unwrap();
    h.run_steps(4);
    let overflow = h.get_by_label("lfo1 synchronized-to-free conversion preview");
    assert!(overflow.accesskit_node().is_disabled());
    assert!(
        overflow
            .accesskit_node()
            .value()
            .is_some_and(|value| value.contains("leaves the canonical free-rate range"))
    );
    overflow.click();
    h.run_steps(4);
    assert_eq!(h.state().1.value("lfo1.sync"), Some(json!("1/64T")));
}

#[test]
fn compact_performance_macro_strip_wraps_without_shrinking_targets() {
    let mut h = Harness::builder()
        .with_size(vec2(320., 620.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .build_ui_state(
            move |ui, (e, d): &mut (Editor, Draft)| {
                e.macro_strip_surface(ui, d, 300.);
            },
            (Editor::default(), fixture()),
        );
    h.run_steps(4);
    let first = h.get_by_label("Macro 1 · macro1").rect();
    let third = h.get_by_label("Macro 3 · macro3").rect();
    let eighth = h.get_by_label("Macro 8 · macro8").rect();
    assert!(first.width() >= 56., "{first:?}");
    assert!(third.top() >= first.bottom(), "{first:?} / {third:?}");
    assert!(eighth.bottom() <= 620., "{eighth:?}");
    for index in 1..=8 {
        let label = format!("Macro {index} · macro{index}");
        assert_eq!(h.query_all_by_label(&label).count(), 1);
    }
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
    h.get_by_label("Matrix slot 1 · Depth").focus();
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
                        .with_keybed(true)
                        .with_audition_touch(true)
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
fn forge_playable_touch_capture_compact() {
    use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
    let Some(path) = std::env::var_os("RIZZ_FORGE_CAPTURE") else {
        return;
    };
    let folder = std::path::PathBuf::from(path);
    std::fs::create_dir_all(&folder).expect("create capture directory");
    let renderer = WgpuTestRenderer::from_render_state(create_render_state(
        default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    ));
    let mut h = Harness::builder()
        .with_size(vec2(420., 520.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .renderer(renderer)
        .build_ui_state(
            move |ui, (editor, draft): &mut (Editor, Draft)| {
                editor.show(ui, draft, Inputs::default());
            },
            (
                Editor {
                    page: Page::Playable,
                    ..Editor::default()
                        .with_keybed(true)
                        .with_audition_touch(true)
                },
                fixture(),
            ),
        );
    h.run_steps(8);
    let frame = h.render().expect("Forge compact touch snapshot");
    assert_eq!(frame.dimensions(), (420, 520));
    frame
        .save(folder.join("playable-touch-420x520.png"))
        .unwrap();
}

fn keybed_key_event(key: egui::Key, pressed: bool, repeat: bool) -> egui::Event {
    keybed_key_event_modifiers(key, pressed, repeat, egui::Modifiers::NONE)
}

fn keybed_key_event_modifiers(
    key: egui::Key,
    pressed: bool,
    repeat: bool,
    modifiers: egui::Modifiers,
) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat,
        modifiers,
    }
}

#[test]
fn playable_keybed_state_markers_use_high_contrast_overlay() {
    for (black, active, sustained) in [
        (false, true, false),
        (false, false, true),
        (false, true, true),
        (true, true, false),
        (true, false, true),
        (true, true, true),
    ] {
        let fill = keybed_state_fill(black, active, sustained);
        let overlay = keybed_overlay_color(fill);
        let alternate = if overlay == theme::BG {
            theme::TEXT
        } else {
            theme::BG
        };
        let overlay_ratio = theme::contrast_ratio(overlay, fill);
        let alternate_ratio = theme::contrast_ratio(alternate, fill);
        assert!(
            overlay_ratio >= 3.,
            "overlay contrast {overlay_ratio} too low for black={black} active={active} sustained={sustained}"
        );
        assert!(
            overlay_ratio >= alternate_ratio,
            "overlay did not choose the higher-contrast ink for black={black} active={active} sustained={sustained}: {overlay_ratio} vs {alternate_ratio}"
        );
    }
}

#[test]
fn playable_keybed_is_hidden_until_host_opts_in() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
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
        );
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Keybed octave").count(), 0);
    assert_eq!(h.query_all_by_label("White key C4 released").count(), 0);

    let mut enabled = playable_harness(vec2(1280., 720.));
    enabled.run_steps(3);
    assert_eq!(enabled.query_all_by_label("Keybed octave").count(), 1);
    assert_eq!(enabled.query_all_by_label("Keybed velocity").count(), 1);
    assert_eq!(enabled.query_all_by_label("Keybed pedal").count(), 1);
    assert_eq!(
        enabled.query_all_by_label("White key C4 released").count(),
        1
    );
}

#[test]
fn playable_keybed_exposes_compact_and_expanded_black_white_geometry() {
    let mut expanded = playable_harness(vec2(1280., 720.));
    expanded.run_steps(4);
    assert_eq!(
        expanded.query_all_by_label_contains("White key").count(),
        15
    );
    assert_eq!(
        expanded.query_all_by_label_contains("Black key").count(),
        10
    );
    let white = expanded.get_by_label("White key C4 released").rect();
    let black = expanded.get_by_label("Black key C#4 released").rect();
    let next_white = expanded.get_by_label("White key D4 released").rect();
    assert!(black.width() < white.width(), "{white:?} {black:?}");
    assert!(black.height() < white.height(), "{white:?} {black:?}");
    assert!(black.bottom() < white.bottom(), "{white:?} {black:?}");
    assert!(white.center().x < black.center().x);
    assert!(black.center().x < next_white.center().x);
    for label in ["Keybed octave", "Keybed velocity", "Keybed pedal"] {
        let control = expanded.get_by_label(label).rect();
        assert!(
            control.bottom() <= white.top() + 0.5,
            "{label} overlaps expanded keys: {control:?} {white:?}"
        );
    }

    let mut compact = playable_harness(vec2(420., 720.));
    compact.run_steps(4);
    assert_eq!(compact.query_all_by_label_contains("White key").count(), 8);
    assert_eq!(compact.query_all_by_label_contains("Black key").count(), 5);
    let compact_white = compact.get_by_label("White key C4 released").rect();
    for label in ["Keybed octave", "Keybed velocity", "Keybed pedal"] {
        let control = compact.get_by_label(label).rect();
        assert!(
            control.bottom() <= compact_white.top() + 0.5,
            "{label} overlaps compact keys: {control:?} {compact_white:?}"
        );
    }
}

#[test]
fn playable_keybed_primary_mouse_hold_is_exact_and_secondary_input_is_inert() {
    use crate::vm::forge::keybed::{KeybedIntent, KeybedOwner};

    let mut h = playable_harness(vec2(1280., 720.));
    let opening_patch = h.state().1.patch().clone();
    h.run_steps(4);
    let pos = h.get_by_label("White key C4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let intents = h.state_mut().0.take_keybed_intents();
    assert_eq!(intents.len(), 1, "primary press should open one hold");
    let KeybedIntent::NoteOn {
        token,
        owner,
        key: 60,
        velocity: 100,
    } = intents[0]
    else {
        panic!("unexpected keybed opening: {intents:?}");
    };
    assert_eq!(owner, KeybedOwner::Pointer(0));
    assert_eq!(h.state().0.keybed.held_count(), 1);
    h.run_steps(2);
    assert_eq!(
        h.query_all_by_label("White key C4 physically held by pointer 0")
            .count(),
        1,
        "held state must be exposed in the key accessibility name"
    );

    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "secondary press must not alter the primary hold"
    );
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "secondary release must not release the primary token"
    );
    assert_eq!(h.state().0.keybed.held_count(), 1);

    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token }]
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("White key C4 released").count(), 1);
    assert_eq!(h.state().1.patch(), &opening_patch);
}

#[test]
fn playable_keybed_black_hit_and_mouse_slide_release_exact_tokens() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let black = h.get_by_label("Black key C#4 released").rect().center();
    let white = h.get_by_label("White key D4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(black),
        egui::Event::PointerButton {
            pos: black,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: black_token,
        key: 61,
        ..
    } = opening[0]
    else {
        panic!("black key hit priority failed: {opening:?}");
    };

    h.event(egui::Event::PointerMoved(white));
    h.run_steps(2);
    let slide = h.state_mut().0.take_keybed_intents();
    assert_eq!(slide.len(), 2, "slide should close then open exactly");
    assert_eq!(slide[0], KeybedIntent::NoteOff { token: black_token });
    let KeybedIntent::NoteOn {
        token: white_token,
        key: 62,
        ..
    } = slide[1]
    else {
        panic!("unexpected slide opening: {slide:?}");
    };
    assert_ne!(black_token, white_token);

    h.event(egui::Event::PointerButton {
        pos: white,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token: white_token }]
    );
}

#[test]
fn playable_keybed_mouse_move_and_release_in_one_frame_keep_slide_order() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let c4 = h.get_by_label("White key C4 released").rect().center();
    let d4 = h.get_by_label("White key D4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(c4),
        egui::Event::PointerButton {
            pos: c4,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: c4_token, ..
    } = opening[0]
    else {
        panic!("unexpected opening: {opening:?}");
    };

    h.input_mut().events.extend([
        egui::Event::PointerMoved(d4),
        egui::Event::PointerButton {
            pos: d4,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let intents = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        intents.len(),
        3,
        "move then release must transfer and close the new token: {intents:?}"
    );
    assert_eq!(intents[0], KeybedIntent::NoteOff { token: c4_token });
    let KeybedIntent::NoteOn {
        token: d4_token,
        key: 62,
        ..
    } = intents[1]
    else {
        panic!("slide did not open D4 before release: {intents:?}");
    };
    assert_eq!(intents[2], KeybedIntent::NoteOff { token: d4_token });
    assert_eq!(h.state().0.keybed.held_count(), 0);
}

#[test]
fn playable_keybed_release_then_move_in_one_frame_does_not_reopen_slide() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let c4 = h.get_by_label("White key C4 released").rect().center();
    let d4 = h.get_by_label("White key D4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(c4),
        egui::Event::PointerButton {
            pos: c4,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn { token, .. } = opening[0] else {
        panic!("unexpected opening: {opening:?}");
    };

    h.input_mut().events.extend([
        egui::Event::PointerButton {
            pos: c4,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerMoved(d4),
    ]);
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token }],
        "movement after release must not transfer or reopen the mouse owner"
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
}

#[test]
fn playable_keybed_multitouch_overlap_and_cancel_use_distinct_exact_tokens() {
    use crate::vm::forge::keybed::{KeybedIntent, KeybedOwner};

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let pos = h.get_by_label("White key C4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(7),
            phase: egui::TouchPhase::Start,
            pos,
            force: None,
        },
    ]);
    h.run_steps(2);
    let first = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        first.len(),
        1,
        "egui's synthesized primary pointer must not duplicate the touch hold"
    );
    let KeybedIntent::NoteOn {
        token: first_token,
        owner: first_owner,
        key: 60,
        ..
    } = first[0]
    else {
        panic!("unexpected first touch opening: {first:?}");
    };
    assert_ne!(first_owner, KeybedOwner::Pointer(0));

    h.event(egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(8),
        phase: egui::TouchPhase::Start,
        pos,
        force: None,
    });
    h.run_steps(2);
    let second = h.state_mut().0.take_keybed_intents();
    assert_eq!(second.len(), 1);
    let KeybedIntent::NoteOn {
        token: second_token,
        owner: second_owner,
        key: 60,
        ..
    } = second[0]
    else {
        panic!("unexpected overlapping touch opening: {second:?}");
    };
    assert_ne!(first_token, second_token);
    assert_ne!(first_owner, second_owner);
    assert_eq!(h.state().0.keybed.held_count(), 2);

    h.event(egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(7),
        phase: egui::TouchPhase::Cancel,
        pos,
        force: None,
    });
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token: first_token }]
    );
    assert_eq!(h.state().0.keybed.held_count(), 1);

    h.event(egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(8),
        phase: egui::TouchPhase::End,
        pos,
        force: None,
    });
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff {
            token: second_token
        }]
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
}

#[test]
fn playable_keybed_mixed_physical_pointer_same_pitch_slide_and_loss_are_exact() {
    use crate::vm::forge::keybed::{KeybedIntent, KeybedOwner};

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let c4 = h.get_by_label("White key C4 released").rect().center();
    let d4 = h.get_by_label("White key D4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(c4),
        egui::Event::PointerButton {
            pos: c4,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let mouse_opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: mouse_c4_token,
        owner: KeybedOwner::Pointer(0),
        key: 60,
        ..
    } = mouse_opening[0]
    else {
        panic!("unexpected mouse opening: {mouse_opening:?}");
    };

    h.event(keybed_key_event(egui::Key::A, true, false));
    h.run_steps(2);
    let physical_opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: physical_token,
        owner: KeybedOwner::Physical(crate::vm::forge::keybed::KeybedPhysicalKey::A),
        key: 60,
        ..
    } = physical_opening[0]
    else {
        panic!("unexpected physical opening: {physical_opening:?}");
    };
    assert_ne!(mouse_c4_token, physical_token);
    assert_eq!(h.state().0.keybed.held_count(), 2);

    h.input_mut().events.push(egui::Event::PointerMoved(d4));
    h.run_steps(2);
    let slide = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        slide.len(),
        2,
        "mixed pointer slide should transfer exactly: {slide:?}"
    );
    assert_eq!(
        slide[0],
        KeybedIntent::NoteOff {
            token: mouse_c4_token
        }
    );
    let KeybedIntent::NoteOn {
        token: mouse_d4_token,
        owner: KeybedOwner::Pointer(0),
        key: 62,
        ..
    } = slide[1]
    else {
        panic!("unexpected mixed slide opening: {slide:?}");
    };
    assert_eq!(h.state().0.keybed.held_count(), 2);

    h.input_mut().events.push(egui::Event::PointerGone);
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff {
            token: mouse_d4_token
        }]
    );
    h.input_mut().events.push(egui::Event::PointerGone);
    h.run_steps(2);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "repeated pointer loss must not duplicate cancellation"
    );
    assert!(h.state().0.keybed.is_held(physical_token));
    assert_eq!(h.state().0.keybed.held_count(), 1);

    h.event(keybed_key_event(egui::Key::A, false, false));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff {
            token: physical_token
        }]
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
}

#[test]
fn playable_keybed_winit_mirrored_touch_move_does_not_duplicate_mouse_owner() {
    use crate::vm::forge::keybed::{KeybedIntent, KeybedOwner};

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let c4 = h.get_by_label("White key C4 released").rect().center();
    let d4 = h.get_by_label("White key D4 released").rect().center();
    let touch = |phase, pos| egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(11),
        phase,
        pos,
        force: None,
    };

    // egui-winit emits the real touch first, then mirrors the first touch as
    // PointerMoved/PointerButton input in the same frame.
    h.input_mut().events.extend([
        touch(egui::TouchPhase::Start, c4),
        egui::Event::PointerMoved(c4),
        egui::Event::PointerButton {
            pos: c4,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        opening.len(),
        1,
        "mirrored primary input must not open a duplicate mouse hold: {opening:?}"
    );
    let KeybedIntent::NoteOn {
        token: c4_token,
        owner,
        key: 60,
        ..
    } = opening[0]
    else {
        panic!("unexpected mirrored touch opening: {opening:?}");
    };
    assert_ne!(owner, KeybedOwner::Pointer(0));

    h.input_mut().events.extend([
        touch(egui::TouchPhase::Move, d4),
        egui::Event::PointerMoved(d4),
    ]);
    h.run_steps(2);
    let slide = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        slide.len(),
        2,
        "mirrored move must not add a second mouse slide: {slide:?}"
    );
    assert_eq!(slide[0], KeybedIntent::NoteOff { token: c4_token });
    let KeybedIntent::NoteOn {
        token: d4_token,
        owner: slide_owner,
        key: 62,
        ..
    } = slide[1]
    else {
        panic!("unexpected mirrored touch slide: {slide:?}");
    };
    assert_eq!(slide_owner, owner);

    h.input_mut().events.extend([
        touch(egui::TouchPhase::End, d4),
        egui::Event::PointerButton {
            pos: d4,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerGone,
    ]);
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token: d4_token }]
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
}

#[test]
fn playable_keybed_mirrored_touch_press_does_not_hide_independent_mouse_slide() {
    use crate::vm::forge::keybed::{KeybedIntent, KeybedOwner};

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let c4 = h.get_by_label("White key C4 released").rect().center();
    let d4 = h.get_by_label("White key D4 released").rect().center();
    let e4 = h.get_by_label("White key E4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(c4),
        egui::Event::PointerButton {
            pos: c4,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: mouse_c4_token,
        owner: KeybedOwner::Pointer(0),
        key: 60,
        ..
    } = opening[0]
    else {
        panic!("unexpected mouse opening: {opening:?}");
    };

    h.input_mut().events.extend([
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(12),
            phase: egui::TouchPhase::Start,
            pos: d4,
            force: None,
        },
        egui::Event::PointerMoved(d4),
        egui::Event::PointerButton {
            pos: d4,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerMoved(e4),
    ]);
    h.run_steps(2);
    let mixed = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        mixed.len(),
        3,
        "touch opening plus independent mouse slide should apply in order: {mixed:?}"
    );
    assert!(
        matches!(mixed[0], KeybedIntent::NoteOn { key: 62, .. }),
        "missing touch opening: {mixed:?}"
    );
    assert_eq!(
        mixed[1],
        KeybedIntent::NoteOff {
            token: mouse_c4_token
        }
    );
    assert!(
        matches!(
            mixed[2],
            KeybedIntent::NoteOn {
                owner: KeybedOwner::Pointer(0),
                key: 64,
                ..
            }
        ),
        "mirrored touch press hid the independent mouse slide: {mixed:?}"
    );
}

#[test]
fn playable_keybed_touch_end_pointer_gone_does_not_cancel_independent_mouse() {
    use crate::vm::forge::keybed::{KeybedIntent, KeybedOwner};

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let c4 = h.get_by_label("White key C4 released").rect().center();
    let d4 = h.get_by_label("White key D4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(c4),
        egui::Event::PointerButton {
            pos: c4,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: mouse_token,
        owner: KeybedOwner::Pointer(0),
        ..
    } = opening[0]
    else {
        panic!("unexpected mouse opening: {opening:?}");
    };
    let touch = |phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(13),
        phase,
        pos: d4,
        force: None,
    };
    h.input_mut().events.extend([
        touch(egui::TouchPhase::Start),
        egui::Event::PointerMoved(d4),
        egui::Event::PointerButton {
            pos: d4,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        touch(egui::TouchPhase::End),
        egui::Event::PointerButton {
            pos: d4,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerGone,
    ]);
    h.run_steps(2);
    let touch_intents = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        touch_intents.len(),
        2,
        "touch should open and close its own token only: {touch_intents:?}"
    );
    assert!(matches!(
        touch_intents[0],
        KeybedIntent::NoteOn { key: 62, .. }
    ));
    assert!(matches!(touch_intents[1], KeybedIntent::NoteOff { .. }));
    assert!(h.state().0.keybed.is_held(mouse_token));
    assert_eq!(h.state().0.keybed.held_count(), 1);

    h.input_mut().events.push(egui::Event::PointerButton {
        pos: c4,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token: mouse_token }]
    );
}

#[test]
fn playable_keybed_unrelated_mouse_release_survives_same_frame_touch_input() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let mouse_pos = h.get_by_label("White key C4 released").rect().center();
    let touch_pos = h.get_by_label("White key D4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(mouse_pos),
        egui::Event::PointerButton {
            pos: mouse_pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: mouse_token,
        key: 60,
        ..
    } = opening[0]
    else {
        panic!("unexpected mouse opening: {opening:?}");
    };

    h.input_mut().events.extend([
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(9),
            phase: egui::TouchPhase::Start,
            pos: touch_pos,
            force: None,
        },
        egui::Event::PointerButton {
            pos: mouse_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let mixed = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        mixed.len(),
        2,
        "touch and unrelated mouse release both apply"
    );
    assert!(
        mixed
            .iter()
            .any(|intent| matches!(intent, KeybedIntent::NoteOn { key: 62, .. })),
        "missing independent touch note-on: {mixed:?}"
    );
    assert!(
        mixed.contains(&KeybedIntent::NoteOff { token: mouse_token }),
        "unrelated mouse release was incorrectly suppressed: {mixed:?}"
    );
}

#[test]
fn playable_keybed_momentary_space_release_survives_late_pedal_focus() {
    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);

    h.event(keybed_key_event(egui::Key::Space, true, false));
    h.run_steps(2);
    assert!(h.state().0.keybed.pedal());

    h.get_by_label("Keybed pedal").focus();
    h.run_steps(2);
    assert!(h.get_by_label("Keybed pedal").is_focused());
    assert!(h.state().0.keybed_pedal_focused);

    h.event(keybed_key_event(egui::Key::Space, false, false));
    h.run_steps(2);
    assert!(
        !h.state().0.keybed.pedal(),
        "late focus must not swallow release of an active momentary pedal hold"
    );
    assert!(!h.state().0.keybed_space_pedal);
}

#[test]
fn playable_keybed_focused_pedal_space_activates_instead_of_dead_key() {
    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    h.get_by_label("Keybed pedal").focus();
    h.run_steps(2);
    assert!(h.get_by_label("Keybed pedal").is_focused());
    assert!(
        h.state().0.keybed_pedal_focused,
        "reference focus tracking did not observe pedal focus"
    );

    h.event(keybed_key_event(egui::Key::Space, true, false));
    h.run_steps(2);
    assert!(
        h.state().0.keybed.pedal(),
        "focused pedal should activate on Space instead of leaving a dead key"
    );
    h.event(keybed_key_event(egui::Key::Space, false, false));
    h.run_steps(2);
    assert!(
        h.state().0.keybed.pedal(),
        "Space release must not double-toggle the focused pedal"
    );

    h.event(keybed_key_event(egui::Key::Space, true, false));
    h.event(keybed_key_event(egui::Key::Space, false, false));
    h.run_steps(3);
    assert!(
        !h.state().0.keybed.pedal(),
        "a second focused Space activation should toggle the pedal back up"
    );
}

#[test]
fn playable_keybed_focused_pedal_keyboard_repeat_does_not_toggle() {
    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    h.get_by_label("Keybed pedal").focus();
    h.run_steps(2);

    for key in [egui::Key::Space, egui::Key::Enter] {
        assert!(!h.state().0.keybed.pedal());
        h.event(keybed_key_event(key, true, false));
        h.run_steps(2);
        assert!(
            h.state().0.keybed.pedal(),
            "initial focused {key:?} activation should toggle the pedal down"
        );
        for _ in 0..3 {
            h.event(keybed_key_event(key, true, true));
            h.run_steps(2);
            assert!(
                h.state().0.keybed.pedal(),
                "held {key:?} repeat must not toggle the pedal again"
            );
        }
        h.event(keybed_key_event(key, false, false));
        h.run_steps(2);
        assert!(h.state().0.keybed.pedal());

        h.event(keybed_key_event(key, true, false));
        h.event(keybed_key_event(key, false, false));
        h.run_steps(3);
        assert!(
            !h.state().0.keybed.pedal(),
            "a fresh {key:?} activation should still toggle the pedal back up"
        );
    }
}

#[test]
fn playable_keybed_space_pedal_sustains_retrigger_and_releases_exactly() {
    use crate::vm::forge::keybed::{KeybedHoldState, KeybedIntent};

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    assert_eq!(h.query_all_by_label("Keybed pedal").count(), 1);

    h.event(keybed_key_event(egui::Key::Space, true, false));
    h.run_steps(2);
    assert!(h.state().0.keybed.pedal());
    assert!(h.state_mut().0.take_keybed_intents().is_empty());

    h.event(keybed_key_event(egui::Key::A, true, false));
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: sustained_token,
        key: 60,
        ..
    } = opening[0]
    else {
        panic!("unexpected pedal opening: {opening:?}");
    };

    h.event(keybed_key_event(egui::Key::A, false, false));
    h.run_steps(2);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "normal key release under pedal must defer note-off"
    );
    assert_eq!(h.state().0.keybed.active_held_count(), 0);
    assert_eq!(h.state().0.keybed.sustained_count(), 1);
    h.run_steps(2);
    assert_eq!(
        h.query_all_by_label("White key C4 latched by physical A")
            .count(),
        1
    );

    h.event(keybed_key_event(egui::Key::A, true, false));
    h.run_steps(2);
    let retrigger = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: active_token,
        key: 60,
        ..
    } = retrigger[0]
    else {
        panic!("unexpected pedal retrigger: {retrigger:?}");
    };
    assert_ne!(active_token, sustained_token);
    assert!(
        h.state().0.keybed.holds().any(|held| {
            held.token == sustained_token && held.state == KeybedHoldState::Sustained
        })
    );
    h.run_steps(2);
    assert_eq!(
        h.query_all_by_label("White key C4 physically held by physical A; latched by physical A")
            .count(),
        1
    );

    h.event(keybed_key_event(egui::Key::Space, false, false));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff {
            token: sustained_token
        }],
        "pedal-up must release only the sustained tail"
    );
    assert!(h.state().0.keybed.is_held(active_token));
    assert_eq!(h.state().0.keybed.active_held_count(), 1);
    assert_eq!(h.state().0.keybed.sustained_count(), 0);
    h.run_steps(2);
    assert_eq!(
        h.query_all_by_label("White key C4 physically held by physical A")
            .count(),
        1
    );

    h.event(keybed_key_event(egui::Key::A, false, false));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff {
            token: active_token
        }]
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("White key C4 released").count(), 1);
}

#[test]
fn playable_keybed_pedal_button_toggles_and_loss_leaves_no_ghost_keys() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    h.get_by_label("Keybed pedal").click();
    h.run_steps(2);
    assert!(h.state().0.keybed.pedal());

    let pos = h.get_by_label("White key C4 released").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn { token, key: 60, .. } = opening[0] else {
        panic!("unexpected mouse opening: {opening:?}");
    };
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "pedal should defer the normal release"
    );
    assert_eq!(h.state().0.keybed.sustained_count(), 1);

    h.state_mut().0.page = Page::Instrument;
    h.run_steps(3);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token }],
        "page loss must release the sustained token exactly once"
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
    assert!(!h.state().0.keybed.pedal());
    h.state_mut().0.page = Page::Playable;
    h.run_steps(3);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "re-showing the keybed must not replay a ghost key"
    );
}

#[test]
fn playable_keybed_accesskit_click_is_complete_tap_without_tab_stop() {
    use crate::vm::forge::keybed::{KeybedIntent, KeybedOwner};

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    h.get_by_label("White key C4 released").click_accesskit();
    h.run_steps(3);
    let intents = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        intents.len(),
        2,
        "accessibility activation should be one tap"
    );
    let KeybedIntent::NoteOn {
        token,
        owner,
        key: 60,
        velocity: 100,
    } = intents[0]
    else {
        panic!("unexpected accessibility tap opening: {intents:?}");
    };
    assert_eq!(owner, KeybedOwner::Pointer(1));
    assert_eq!(intents[1], KeybedIntent::NoteOff { token });
    assert_eq!(h.state().0.keybed.held_count(), 0);
}

#[test]
fn playable_keybed_physical_keys_capture_velocity_ignore_repeat_and_release_on_loss() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    let opening_patch = h.state().1.patch().clone();
    h.run_steps(4);
    h.event(keybed_key_event(egui::Key::V, true, false));
    h.run_steps(2);
    assert_eq!(h.state().0.keybed.velocity(), 101);

    h.event(keybed_key_event(egui::Key::A, true, false));
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    assert_eq!(opening.len(), 1);
    let KeybedIntent::NoteOn {
        token,
        key: 60,
        velocity: 101,
        ..
    } = opening[0]
    else {
        panic!("unexpected physical opening: {opening:?}");
    };
    h.event(keybed_key_event(egui::Key::A, true, true));
    h.run_steps(2);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "physical key repeat must not duplicate or retrigger the hold"
    );
    assert_eq!(h.state().0.keybed.held_count(), 1);

    h.event(keybed_key_event(egui::Key::X, true, false));
    h.run_steps(2);
    assert_eq!(h.state().0.keybed.octave(), 5);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "octave shift must not release or retrigger the held pitch"
    );
    h.event(keybed_key_event(egui::Key::A, false, false));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token }]
    );

    h.event(keybed_key_event(egui::Key::A, true, false));
    h.run_steps(2);
    let octave_opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token: octave_token,
        key: 72,
        ..
    } = octave_opening[0]
    else {
        panic!("octave shift should affect subsequent notes: {octave_opening:?}");
    };
    h.state_mut().0.page = Page::Instrument;
    h.run_steps(3);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff {
            token: octave_token
        }]
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
    assert_eq!(h.state().1.patch(), &opening_patch);
}

#[test]
fn playable_keybed_typing_repeat_and_modifier_conflicts_are_suppressed() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    assert_eq!(h.state().0.keybed.octave(), 4);
    assert_eq!(h.state().0.keybed.velocity(), 100);

    h.event(keybed_key_event(egui::Key::X, true, false));
    h.run_steps(2);
    assert_eq!(h.state().0.keybed.octave(), 5);
    for _ in 0..3 {
        h.event(keybed_key_event(egui::Key::X, true, true));
    }
    h.event(keybed_key_event(egui::Key::X, false, false));
    h.run_steps(2);
    assert_eq!(
        h.state().0.keybed.octave(),
        5,
        "octave key repeat must not keep shifting"
    );

    h.event(keybed_key_event(egui::Key::V, true, false));
    h.run_steps(2);
    assert_eq!(h.state().0.keybed.velocity(), 101);
    for _ in 0..3 {
        h.event(keybed_key_event(egui::Key::V, true, true));
    }
    h.event(keybed_key_event(egui::Key::V, false, false));
    h.run_steps(2);
    assert_eq!(
        h.state().0.keybed.velocity(),
        101,
        "velocity key repeat must not keep stepping"
    );
    assert!(h.state_mut().0.take_keybed_intents().is_empty());

    for (key, modifiers) in [
        (egui::Key::A, egui::Modifiers::CTRL),
        (egui::Key::X, egui::Modifiers::ALT),
        (egui::Key::V, egui::Modifiers::CTRL),
        (egui::Key::Space, egui::Modifiers::ALT),
    ] {
        h.event(keybed_key_event_modifiers(key, true, false, modifiers));
        h.run_steps(1);
        h.event(keybed_key_event_modifiers(key, false, false, modifiers));
        h.run_steps(1);
    }
    h.run_steps(3);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "Ctrl/Alt-conflicting performance presses must not emit keybed intents"
    );
    assert_eq!(h.state().0.keybed.octave(), 5);
    assert_eq!(h.state().0.keybed.velocity(), 101);
    assert!(!h.state().0.keybed.pedal());
    assert_eq!(h.state().0.keybed.held_count(), 0);

    h.event(keybed_key_event(egui::Key::A, true, false));
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let [KeybedIntent::NoteOn { token, .. }] = opening.as_slice() else {
        panic!("unmodified physical key should still open after conflict rejection: {opening:?}");
    };
    h.event(keybed_key_event_modifiers(
        egui::Key::A,
        false,
        false,
        egui::Modifiers::CTRL,
    ));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token: *token }],
        "a modifier chord must not trap the release of an already-held key"
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);
}

#[test]
fn playable_keybed_full_typing_row_maps_physical_keys() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let cases = [
        (egui::Key::A, 60),
        (egui::Key::W, 61),
        (egui::Key::S, 62),
        (egui::Key::E, 63),
        (egui::Key::D, 64),
        (egui::Key::F, 65),
        (egui::Key::T, 66),
        (egui::Key::G, 67),
        (egui::Key::Y, 68),
        (egui::Key::H, 69),
        (egui::Key::U, 70),
        (egui::Key::J, 71),
        (egui::Key::K, 72),
        (egui::Key::O, 73),
        (egui::Key::L, 74),
        (egui::Key::P, 75),
        (egui::Key::Semicolon, 76),
    ];
    for (key, expected_note) in cases {
        h.event(keybed_key_event(key, true, false));
        h.run_steps(1);
        let opening = h.state_mut().0.take_keybed_intents();
        let [
            KeybedIntent::NoteOn {
                token,
                key: note,
                velocity: 100,
                ..
            },
        ] = opening.as_slice()
        else {
            panic!("physical {key:?} should open exactly one note: {opening:?}");
        };
        assert_eq!(
            *note, expected_note,
            "physical {key:?} mapped to the wrong key"
        );
        h.event(keybed_key_event(key, false, false));
        h.run_steps(1);
        assert_eq!(
            h.state_mut().0.take_keybed_intents(),
            vec![KeybedIntent::NoteOff { token: *token }],
            "physical {key:?} release must retire its exact token"
        );
    }
    assert_eq!(h.state().0.keybed.held_count(), 0);
}

#[test]
fn playable_keybed_window_blur_releases_physical_hold_exactly_once() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    h.event(keybed_key_event(egui::Key::A, true, false));
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let [KeybedIntent::NoteOn { token, key: 60, .. }] = opening.as_slice() else {
        panic!("unexpected physical opening before blur: {opening:?}");
    };

    h.input_mut().focused = false;
    h.event(egui::Event::WindowFocused(false));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token: *token }],
        "window blur must retire the active physical hold exactly once"
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);

    h.run_steps(2);
    assert!(h.state_mut().0.take_keybed_intents().is_empty());
    h.input_mut().focused = true;
    h.event(egui::Event::WindowFocused(true));
    h.run_steps(3);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "focus return must not replay or duplicate blur cleanup"
    );
}

#[test]
fn playable_keybed_piano_keys_use_physical_layout_position() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let physical_a = |pressed| egui::Event::Key {
        // AZERTY reports the logical letter at the physical A position as Q.
        key: egui::Key::Q,
        physical_key: Some(egui::Key::A),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    h.input_mut().events.push(physical_a(true));
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    assert_eq!(
        opening.len(),
        1,
        "physical A must open C4 on AZERTY: {opening:?}"
    );
    let KeybedIntent::NoteOn {
        token,
        key: 60,
        velocity: 100,
        ..
    } = opening[0]
    else {
        panic!("unexpected physical-layout opening: {opening:?}");
    };
    h.input_mut().events.push(physical_a(false));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token }]
    );
}

#[test]
fn playable_keybed_layout_controls_use_physical_positions_without_piano_collision() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let positioned = |logical, physical, pressed| egui::Event::Key {
        key: logical,
        physical_key: Some(physical),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };

    // On AZERTY the logical Z keycap occupies the physical W piano position.
    // It is a piano key, not the positional octave-down control.
    h.input_mut()
        .events
        .push(positioned(egui::Key::Z, egui::Key::W, true));
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let KeybedIntent::NoteOn {
        token,
        key: 61,
        velocity: 100,
        ..
    } = opening[0]
    else {
        panic!("physical W should remain a piano key on AZERTY: {opening:?}");
    };
    assert_eq!(h.state().0.keybed.octave(), 4);
    h.input_mut()
        .events
        .push(positioned(egui::Key::Z, egui::Key::W, false));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token }]
    );

    // The physical Z position performs octave-down even though AZERTY labels
    // that key W.
    h.input_mut()
        .events
        .push(positioned(egui::Key::W, egui::Key::Z, true));
    h.run_steps(2);
    assert_eq!(h.state().0.keybed.octave(), 3);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "octave-down must not emit a note"
    );
}

#[test]
fn playable_keybed_controls_precede_audition_controls_in_tab_order() {
    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    h.get_by_label("Keybed octave").focus();
    h.run_steps(2);
    assert!(h.get_by_label("Keybed octave").is_focused());
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(h.get_by_label("Keybed velocity").is_focused());
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(h.get_by_label("Keybed pedal").is_focused());
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(h.get_by_label("Audition pitch").is_focused());
}

#[test]
fn playable_audition_touch_is_hidden_until_host_opts_in() {
    let mut h = Harness::builder()
        .with_size(vec2(1280., 720.))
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
        );
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Audition hold C4").count(), 0);
    assert_eq!(
        h.query_all_by_label("Compare soft and hard audition velocity at C4")
            .count(),
        0
    );

    let mut enabled = playable_harness(vec2(1280., 720.));
    enabled.run_steps(3);
    assert_eq!(enabled.query_all_by_label("Audition hold C4").count(), 1);
}

#[test]
fn playable_audition_touch_selects_velocity_compares_and_releases_on_blur() {
    use crate::vm::forge::touch::{AUDITION_HARD_VELOCITY, AUDITION_SOFT_VELOCITY, AuditionIntent};

    let mut h = playable_harness(vec2(1280., 720.));
    let opening_patch = h.state().1.patch().clone();
    h.run_steps(4);
    for label in [
        "Audition pitch",
        "Audition velocity",
        "Audition soft",
        "Audition hard",
        "Audition hold C4",
        "Compare soft and hard audition velocity at C4",
    ] {
        assert_eq!(h.query_all_by_label(label).count(), 1, "{label}");
    }

    h.get_by_label("Audition pitch").focus();
    h.run_steps(2);
    for label in [
        "Audition velocity",
        "Audition soft",
        "Audition hard",
        "Audition hold C4",
        "Compare soft and hard audition velocity at C4",
    ] {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        assert!(h.get_by_label(label).is_focused(), "Tab to {label}");
    }

    h.get_by_label("Audition soft").click();
    h.run_steps(2);
    assert_eq!(
        h.state().0.audition_touch.velocity(),
        AUDITION_SOFT_VELOCITY
    );
    h.get_by_label("Audition hard").click();
    h.run_steps(2);
    assert_eq!(
        h.state().0.audition_touch.velocity(),
        AUDITION_HARD_VELOCITY
    );

    h.get_by_label("Compare soft and hard audition velocity at C4")
        .click();
    h.run_steps(2);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(
        intents,
        vec![AuditionIntent::CompareVelocities {
            key: 60,
            soft_velocity: AUDITION_SOFT_VELOCITY,
            hard_velocity: AUDITION_HARD_VELOCITY,
        }]
    );

    let hold = h.get_by_label("Audition hold C4");
    hold.focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(
        intents.len(),
        1,
        "keyboard activation should latch one hold"
    );
    let AuditionIntent::NoteOn {
        token,
        key: 60,
        velocity: AUDITION_HARD_VELOCITY,
    } = intents[0]
    else {
        panic!("unexpected hold intents: {intents:?}");
    };
    assert_eq!(h.state().0.audition_touch.held_count(), 1);

    h.get_by_label("Audition hold C4").click();
    h.run_steps(3);
    let mouse_cleanup = h.state_mut().0.take_audition_intents();
    assert_eq!(mouse_cleanup, vec![AuditionIntent::NoteOff { token }]);
    assert_eq!(h.state().0.audition_touch.held_count(), 0);

    let hold = h.get_by_label("Audition hold C4");
    hold.focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(
        intents.len(),
        1,
        "second keyboard activation should latch again"
    );
    let AuditionIntent::NoteOn { token, .. } = intents[0] else {
        panic!("unexpected second hold intents: {intents:?}");
    };
    assert_eq!(h.state().0.audition_touch.held_count(), 1);

    h.state_mut().0.page = Page::Instrument;
    h.run_steps(3);
    let cleanup = h.state_mut().0.take_audition_intents();
    assert_eq!(cleanup, vec![AuditionIntent::NoteOff { token }]);
    assert_eq!(h.state().0.audition_touch.held_count(), 0);
    assert_eq!(h.state().1.patch(), &opening_patch);
}

#[test]
fn playable_audition_batched_mouse_click_is_complete_tap_not_orphaned_hold() {
    use crate::vm::forge::touch::AuditionIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let pos = h.get_by_label("Audition hold C4").rect().center();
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
    h.run_steps(3);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(
        intents.len(),
        2,
        "batched click should emit one complete tap"
    );
    let AuditionIntent::NoteOn { token, .. } = intents[0] else {
        panic!("unexpected tap opening: {intents:?}");
    };
    assert_eq!(intents[1], AuditionIntent::NoteOff { token });
    assert_eq!(h.state().0.audition_touch.held_count(), 0);
    assert!(h.state().0.audition_latched_hold.is_none());
}

#[test]
fn playable_audition_secondary_button_never_opens_repeated_holds() {
    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let pos = h.get_by_label("Audition hold C4").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(8);
    assert!(
        h.state_mut().0.take_audition_intents().is_empty(),
        "a secondary press must not emit repeated momentary taps"
    );
    assert_eq!(h.state().0.audition_touch.held_count(), 0);

    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert!(h.state_mut().0.take_audition_intents().is_empty());
}

#[test]
fn playable_audition_touch_cancel_releases_open_hold() {
    use crate::vm::forge::touch::AuditionIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let pos = h.get_by_label("Audition hold C4").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(7),
            phase: egui::TouchPhase::Start,
            pos,
            force: None,
        },
    ]);
    h.run_steps(2);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(intents.len(), 1);
    let AuditionIntent::NoteOn { token, .. } = intents[0] else {
        panic!("unexpected hold opening: {intents:?}");
    };

    // OS touch cancellation may arrive without a matching primary-button
    // release, leaving egui's emulated primary button logically down.
    h.event(egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(7),
        phase: egui::TouchPhase::Cancel,
        pos,
        force: None,
    });
    h.run_steps(3);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(intents, vec![AuditionIntent::NoteOff { token }]);
    assert_eq!(h.state().0.audition_touch.held_count(), 0);
}

#[test]
fn playable_audition_keyboard_repeat_does_not_toggle_latch() {
    use crate::vm::forge::touch::AuditionIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let hold = h.get_by_label("Audition hold C4");
    hold.focus();
    h.run_steps(2);
    h.key_down(egui::Key::Enter);
    h.run_steps(2);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(intents.len(), 1, "first activation should latch one hold");
    let AuditionIntent::NoteOn { token, .. } = intents[0] else {
        panic!("unexpected latch opening: {intents:?}");
    };
    assert_eq!(h.state().0.audition_touch.held_count(), 1);

    h.key_down(egui::Key::Enter);
    h.run_steps(3);
    assert!(
        h.state_mut().0.take_audition_intents().is_empty(),
        "holding the key must not toggle the latch on repeat"
    );
    assert_eq!(h.state().0.audition_touch.held_count(), 1);
    h.key_up(egui::Key::Enter);
    h.run_steps(2);

    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(intents, vec![AuditionIntent::NoteOff { token }]);
    assert_eq!(h.state().0.audition_touch.held_count(), 0);
}

#[test]
fn playable_audition_pointer_hold_survives_click_threshold_movement() {
    use crate::vm::forge::touch::AuditionIntent;

    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let pos = h.get_by_label("Audition hold C4").rect().center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(intents.len(), 1, "press should open one hold");
    let AuditionIntent::NoteOn { token, .. } = intents[0] else {
        panic!("unexpected hold opening: {intents:?}");
    };

    let outside = pos + vec2(72., 0.);
    h.event(egui::Event::PointerMoved(outside));
    h.run_steps(60);
    assert!(
        h.state_mut().0.take_audition_intents().is_empty(),
        "movement or a long press must not release before pointer-up"
    );
    assert_eq!(h.state().0.audition_touch.held_count(), 1);

    h.event(egui::Event::PointerButton {
        pos: outside,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    let intents = h.state_mut().0.take_audition_intents();
    assert_eq!(intents, vec![AuditionIntent::NoteOff { token }]);
    assert_eq!(h.state().0.audition_touch.held_count(), 0);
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
fn playable_rotary_note_name_entry_commits_rejects_and_cancels() {
    let mut h = playable_harness(vec2(1280., 720.));
    h.run_steps(4);
    let label = "Cutoff · filter1.cutoff";
    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("A4+25ct".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let committed = h.state().1.plain("filter1.cutoff").unwrap();
    let expected = 440. * 2_f64.powf(25. / 1200.);
    assert!(
        (committed - expected).abs() < 1e-6,
        "note entry must commit equal-tempered frequency: {committed} vs {expected}"
    );
    let committed_patch = h.state().1.patch().clone();

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("C#".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(
        h.state().1.patch(),
        &committed_patch,
        "ambiguous octave rejection must be nonmutating"
    );
    assert_eq!(
        h.query_all_by_label(
            "Forge cutoff note entry requires an explicit octave; `c#` is ambiguous without one",
        )
        .count(),
        1,
        "ambiguous octave must surface the shared rejection reason"
    );

    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("C3".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(
        h.state().1.patch(),
        &committed_patch,
        "escape after note entry must restore the exact opening representation"
    );
    assert!(
        (h.state().1.plain("filter1.cutoff").unwrap() - expected).abs() < 1e-6,
        "cancelled note entry must not alter the sounding frequency"
    );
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
fn dirty_draft_replacement_confirmation_cancel_restores_row_focus_without_mutation() {
    let mut draft = fixture();
    draft.set_plain("osc1.pos", 0.62).unwrap();
    let opening = draft.patch().clone();
    let presets = bank(&fixture());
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
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 002")
        .click();
    h.run_steps(4);

    assert_eq!(h.state().1.patch(), &opening, "prompt must not replace");
    assert!(
        h.query_all_by_label("Replace dirty draft with Study 002?")
            .count()
            > 0
    );
    assert!(h.query_all_by_label("Keep current sound").count() > 0);
    assert!(h.query_all_by_label("Replace current sound").count() > 0);
    assert_eq!(
        h.query_all_by_label("Study 002").count(),
        0,
        "pending confirmation must not remain underneath the preset picker rows"
    );

    h.get_by_label("Keep current sound").click();
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &opening, "cancel must not mutate");
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 002")
            .is_focused(),
        "cancel must return focus to the activating row"
    );
}

#[test]
fn replacement_confirmation_is_discarded_when_the_draft_is_reset() {
    let mut draft = fixture();
    let original = draft.patch().clone();
    draft.set_plain("osc1.pos", 0.62).unwrap();
    let presets = bank(&fixture());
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
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 002")
        .click();
    h.run_steps(4);
    assert!(h.query_all_by_label("Replace current sound").count() > 0);

    h.get_by_label("Cancel").click();
    h.run_steps(4);

    assert_eq!(h.state().1.patch(), &original);
    assert_eq!(h.state().1.name(), "Wobble 1/8T");
    assert_eq!(h.query_all_by_label("Replace current sound").count(), 0);
    assert_eq!(h.query_all_by_label("Keep current sound").count(), 0);
}

#[test]
fn dirty_draft_replacement_confirmation_confirm_applies_candidate() {
    let mut draft = fixture();
    draft.set_plain("osc1.pos", 0.62).unwrap();
    let opening = draft.patch().clone();
    let presets = bank(&fixture());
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
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 002")
        .click();
    h.run_steps(4);
    h.get_by_label("Replace current sound").click();
    h.run_steps(4);

    assert_eq!(h.state().1.name(), "Study 002");
    assert_ne!(h.state().1.patch(), &opening);
    assert_eq!(h.query_all_by_label("Keep current sound").count(), 0);
}

#[test]
fn clean_factory_row_activation_replaces_without_confirmation() {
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
    h.get_by_label("Choose preset").click();
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Study 002")
        .click();
    h.run_steps(4);

    assert_eq!(h.state().1.name(), "Study 002");
    assert_eq!(h.query_all_by_label("Replace current sound").count(), 0);
}

#[test]
fn audition_preview_does_not_make_clean_origin_require_confirmation() {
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
    h.get_by_label("Choose preset").click();
    h.run_steps(4);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);

    assert_eq!(
        h.state().1.name(),
        "Study 002",
        "clean-origin audition continues"
    );
    assert_eq!(h.query_all_by_label("Replace current sound").count(), 0);
}

#[test]
fn reactivating_the_pre_audition_sound_is_not_a_noop() {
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
    h.get_by_label("Choose preset").click();
    h.run_steps(4);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(h.state().1.name(), "Study 002");

    h.get_by_role_and_label(egui::accesskit::Role::Button, "Wobble 1/8T")
        .click();
    h.run_steps(4);
    assert_eq!(h.state().1.name(), "Wobble 1/8T");
    assert_eq!(h.query_all_by_label("Replace current sound").count(), 0);
}

#[test]
fn search_replacement_confirmation_cancel_restores_search_focus_without_mutation() {
    let mut draft = fixture();
    draft.set_plain("osc1.pos", 0.62).unwrap();
    let opening = draft.patch().clone();
    let presets = bank(&fixture());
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
    h.event(egui::Event::Text("study 002".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);

    assert_eq!(
        h.state().1.patch(),
        &opening,
        "search confirmation must not replace"
    );
    assert!(
        h.query_all_by_label("Replace dirty draft with Study 002?")
            .count()
            > 0
    );
    h.get_by_label("Keep current sound").click();
    h.run_steps(4);

    assert_eq!(
        h.state().1.patch(),
        &opening,
        "search cancel must not mutate"
    );
    assert!(
        h.get_by_label("Find preset").is_focused(),
        "cancel must return focus to the activating search field"
    );
}

#[test]
fn missing_custom_origin_prompts_even_without_local_edits() {
    let custom_patch =
        json!({"version":1,"preset":"Missing Custom","set":{"osc1.pos":0.25},"route":[]});
    let draft = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 14,
        },
        custom_patch,
    )
    .unwrap();
    let presets =
        vec![Preset::from_factory(rizz_dsp::forge::presets::find("Wobble 1/8T").unwrap()).unwrap()];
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
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Wobble 1/8T")
        .click();
    h.run_steps(4);

    assert_eq!(h.state().1.name(), "Missing Custom");
    assert!(
        h.query_all_by_label("Replace custom patch with Wobble 1/8T?")
            .count()
            > 0
    );
}

#[test]
fn library_backed_custom_origin_replaces_without_confirmation() {
    let custom = Preset {
        name: "Saved Custom".into(),
        patch: json!({"version":1,"preset":"Saved Custom","set":{"osc1.pos":0.25},"route":[]}),
        mappings: vec![],
    };
    let draft = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 14,
        },
        custom.patch.clone(),
    )
    .unwrap();
    let presets = vec![
        custom,
        Preset::from_factory(rizz_dsp::forge::presets::find("Wobble 1/8T").unwrap()).unwrap(),
    ];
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
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Wobble 1/8T")
        .click();
    h.run_steps(4);

    assert_eq!(h.state().1.name(), "Wobble 1/8T");
    assert_eq!(h.query_all_by_label("Replace current sound").count(), 0);
}

#[test]
fn same_current_preset_activation_is_a_noop_without_confirmation() {
    let draft = fixture();
    let presets = bank(&draft);
    let opening_revision = draft.edit_revision();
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
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Wobble 1/8T")
        .click();
    h.run_steps(4);

    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(h.state().1.edit_revision(), opening_revision);
    assert_eq!(h.query_all_by_label("Replace current sound").count(), 0);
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
fn covered_rotary_pointer_press_does_not_steal_focus() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(240., 180.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (d, rect): &mut (Draft, Option<egui::Rect>)| {
                let mut active = None;
                if let Some(outcome) =
                    super::scalar::rotary_control(ui, d, "macro1", 64., &mut active)
                {
                    *rect = Some(outcome.response.rect);
                    ui.allocate_rect(outcome.response.rect, egui::Sense::click());
                }
            },
            (d, None),
        );
    h.run_steps(3);
    let rect = h.state().1.expect("rotary rect");
    let pos = rect.center();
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
    h.run_steps(2);
    assert!(!h.get_by_label("Macro 1 · macro1").is_focused());
}

#[test]
fn quick_command_click_batched_in_one_frame_opens_exact_entry() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(240., 180.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (d, rect): &mut (Draft, Option<egui::Rect>)| {
                let mut active = None;
                if let Some(outcome) =
                    super::scalar::rotary_control(ui, d, "macro1", 64., &mut active)
                {
                    *rect = Some(outcome.response.rect);
                }
            },
            (d, None),
        );
    h.run_steps(3);
    let pos = h.state().1.expect("rotary rect").center();
    h.input_mut().events.extend([
        egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::COMMAND,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::COMMAND,
        },
    ]);
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("0.62".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().0.patch()["set"]["macro1"], json!(0.62));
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
    assert!(osc1.tuning_text.contains("detune +0st25.00ct"));
    assert!(osc1.tuning_text.contains("curve 2.000 r"));
    assert_eq!(osc1.tuning_controls[1].unit, "cents");
    assert_eq!(osc1.tuning_controls[2].unit, "r");
}

#[test]
fn osc1_detune_exact_entry_accepts_signed_zero_composite_pitch() {
    let mut h = oscillator_detail_harness();
    h.run_steps(4);
    let opening = h.state().1.patch().clone();
    let label = "Detune · osc1.detune";

    h.get_by_label(label)
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_steps(4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("-0st1ct".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.patch(), &opening);
    assert_eq!(
        h.get_by_role(egui::accesskit::Role::TextInput)
            .accesskit_node()
            .data()
            .invalid(),
        Some(egui::accesskit::Invalid::True),
        "negative base-detune pitch entry remains retryable"
    );

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text("+0st25.00ct".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().1.patch()["set"]["osc1.detune"], json!(0.25));
    assert_eq!(
        h.query_all_by_role(egui::accesskit::Role::TextInput)
            .count(),
        0
    );
    let osc1 = h.state().0.sound.oscillator_sections[0]
        .as_ref()
        .map(|(_, _, _, view)| view)
        .unwrap();
    assert_eq!(osc1.tuning_controls[1].value_text, "+0st25.00ct");
    assert_eq!(
        osc1.tuning_controls[1].accessibility_value,
        "plus 0 semitones and 25.00 cents"
    );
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
    let ruler = h.get_by_label("Filter 1 cutoff frequency ruler landmark");
    let ruler_value = ruler.accesskit_node().value().unwrap_or_default();
    assert!(ruler_value.contains("Cutoff 1.000 kHz"), "{ruler_value}");
    assert!(
        ruler
            .accesskit_node()
            .description()
            .unwrap_or_default()
            .contains("octave"),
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

#[test]
fn forge_filter_ruler_capture_compact() {
    use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
    let Some(path) = std::env::var_os("RIZZ_FORGE_FILTER_CAPTURE") else {
        return;
    };
    let folder = std::path::PathBuf::from(path);
    assert!(folder.is_absolute());
    std::fs::create_dir_all(&folder).expect("create filter capture directory");
    let renderer = WgpuTestRenderer::from_render_state(create_render_state(
        default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    ));
    let mut h = Harness::builder()
        .with_size(vec2(420., 900.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .renderer(renderer)
        .build_ui_state(
            move |ui, (editor, draft): &mut (Editor, Draft)| {
                editor.show(ui, draft, Inputs::default());
            },
            (
                Editor {
                    page: Page::Filter,
                    ..Editor::default()
                },
                fixture(),
            ),
        );
    h.run_steps(6);
    let frame = h.render().expect("Forge compact filter-ruler snapshot");
    assert_eq!(frame.dimensions(), (420, 900));
    frame
        .save(folder.join("filter-ruler-compact-420x900.png"))
        .unwrap();

    let mut disabled_draft = fixture();
    disabled_draft.set("filter1.mode", json!("off")).unwrap();
    let renderer = WgpuTestRenderer::from_render_state(create_render_state(
        default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    ));
    let mut disabled = Harness::builder()
        .with_size(vec2(420., 900.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::install)
        .renderer(renderer)
        .build_ui_state(
            move |ui, (editor, draft): &mut (Editor, Draft)| {
                editor.show(ui, draft, Inputs::default());
            },
            (
                Editor {
                    page: Page::Filter,
                    ..Editor::default()
                },
                disabled_draft,
            ),
        );
    disabled.run_steps(6);
    let frame = disabled
        .render()
        .expect("Forge disabled compact filter-ruler snapshot");
    frame
        .save(folder.join("filter-ruler-disabled-compact-420x900.png"))
        .unwrap();
}

#[test]
fn filter_pair_interval_accesskit_tracks_swaps_and_bypass_without_mutation() {
    let mut draft = fixture();
    draft.set("filter2.mode", json!("low")).unwrap();
    draft.set_plain("filter1.cutoff", 1000.).unwrap();
    draft.set_plain("filter2.cutoff", 2000.).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (editor, draft): &mut (Editor, Draft)| {
                editor.show(ui, draft, Inputs::default());
            },
            (
                Editor {
                    page: Page::Filter,
                    ..Editor::default()
                },
                draft,
            ),
        );
    h.run_steps(5);
    macro_rules! interval_node {
        ($harness:expr) => {
            $harness
                .root()
                .children_recursive()
                .find(|node| {
                    node.accesskit_node().label().as_deref() == Some("Filter pair interval readout")
                })
                .expect("filter pair interval readout")
        };
    }
    let interval = interval_node!(h);
    assert_eq!(
        interval.accesskit_node().value().as_deref(),
        Some("F2/F1 +1 oct · +12 st · ×2")
    );
    let description = interval
        .accesskit_node()
        .description()
        .expect("filter pair interval description");
    assert!(description.contains("plus 1 octave"));
    assert!(description.contains("plus 12 semitones"));
    assert!(description.contains("exactly 2 to 1"));
    assert!(description.contains("presentation only"));
    let opening_patch = h.state().1.patch().clone();
    let opening_revision = h.state().1.edit_revision();
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &opening_patch);
    assert_eq!(h.state().1.edit_revision(), opening_revision);

    h.state_mut().1.set_plain("filter1.cutoff", 2000.).unwrap();
    h.state_mut().1.set_plain("filter2.cutoff", 1000.).unwrap();
    h.run_steps(4);
    assert_eq!(
        interval_node!(h).accesskit_node().value().as_deref(),
        Some("F2/F1 -1 oct · -12 st · ×0.5")
    );

    h.state_mut().1.set("filter1.mode", json!("off")).unwrap();
    h.run_steps(4);
    let bypassed = interval_node!(h);
    assert_eq!(
        bypassed.accesskit_node().value().as_deref(),
        Some("F2/F1 -1 oct · -12 st · ×0.5 · F1 bypassed")
    );
    assert!(
        bypassed
            .accesskit_node()
            .description()
            .is_some_and(|description| description.contains("filter 1 is bypassed")
                && description.contains("inactive mathematical comparison"))
    );
}

#[test]
fn filter_frequency_ruler_accesskit_reports_pitch_tie_policy() {
    let mut d = fixture();
    d.set_plain("filter1.cutoff", 440. * 2_f64.powf(1. / 24.))
        .unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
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
    let value = h
        .get_by_label("Filter 1 cutoff frequency ruler landmark")
        .accesskit_node()
        .value()
        .expect("frequency ruler pitch-tie inspection value");
    assert!(
        value.contains("exactly halfway between adjacent pitches"),
        "{value}"
    );
    assert!(
        value.contains("deterministic tie resolves upward to A#4"),
        "{value}"
    );
    assert!(value.contains("does not quantize the frequency"), "{value}");
}

#[test]
fn filter_frequency_ruler_keyboard_cent_octave_and_accesskit_moves() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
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
    let label = "Filter 1 cutoff frequency ruler landmark";
    let ruler_node = h.get_by_label(label).accesskit_node();
    for action in [
        egui::accesskit::Action::Increment,
        egui::accesskit::Action::Decrement,
    ] {
        assert!(
            ruler_node.data().supports_action(action),
            "frequency ruler does not advertise {action:?}"
        );
    }
    let inspection_value = h
        .get_by_label(label)
        .accesskit_node()
        .value()
        .expect("frequency ruler inspection value");
    assert!(inspection_value.contains("Frequency inspection: The octave band"));
    assert!(inspection_value.contains("nearest musical pitch"));
    assert!(inspection_value.contains("G5, 34.76 cents sharp"));
    assert!(inspection_value.contains("does not quantize the frequency"));
    let ruler_help = h
        .get_by_label(label)
        .accesskit_node()
        .description()
        .unwrap_or_default();
    assert!(ruler_help.contains("semitones"), "{ruler_help}");
    assert!(ruler_help.contains("octaves"), "{ruler_help}");
    assert!(ruler_help.contains("cents offset"), "{ruler_help}");
    assert!(
        ruler_help.contains("refuse endpoint overflow"),
        "{ruler_help}"
    );
    h.get_by_label(label).focus();
    h.run_steps(2);
    let initial = h.state().1.plain("filter1.cutoff").unwrap();

    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    let cent = h.state().1.plain("filter1.cutoff").unwrap();
    assert!(
        (cent / initial - 2_f64.powf(1. / 1200.)).abs() < 1e-5,
        "one cent result {initial} -> {cent}"
    );

    assert!(
        h.get_by_label(label).is_focused(),
        "frequency ruler lost focus after cent edit"
    );
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(3);
    let returned = h.state().1.plain("filter1.cutoff").unwrap();
    assert!(
        (returned / initial - 1.).abs() < 1e-5,
        "cent reversal result {initial} -> {returned}"
    );

    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    let semitone = h.state().1.plain("filter1.cutoff").unwrap();
    assert!(
        (semitone / initial - 2_f64.powf(1. / 12.)).abs() < 1e-5,
        "one semitone result {initial} -> {semitone}"
    );
    let semitone_value = h
        .get_by_label(label)
        .accesskit_node()
        .value()
        .expect("frequency ruler semitone inspection value");
    assert!(
        semitone_value.contains("34.76 cents sharp"),
        "cents offset was not preserved: {semitone_value}"
    );
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    let semitone_returned = h.state().1.plain("filter1.cutoff").unwrap();
    assert!(
        (semitone_returned / initial - 1.).abs() < 1e-5,
        "semitone reversal result {initial} -> {semitone_returned}"
    );

    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowUp);
    h.run_steps(3);
    let octave = h.state().1.plain("filter1.cutoff").unwrap();
    assert!(
        (octave / initial - 2.).abs() < 1e-5,
        "octave result {initial} -> {octave}"
    );

    h.get_by_label(label).increment_accesskit();
    h.run_steps(3);
    let incremented = h.state().1.plain("filter1.cutoff").unwrap();
    assert!(
        incremented > octave,
        "accesskit increment {octave} -> {incremented}"
    );
    h.get_by_label(label).decrement_accesskit();
    h.run_steps(3);
    let decremented = h.state().1.plain("filter1.cutoff").unwrap();
    assert!(
        (decremented / octave - 1.).abs() < 1e-5,
        "accesskit reversal {octave} -> {decremented}"
    );
}

#[test]
fn filter_frequency_ruler_keyboard_pitch_endpoint_refusal_is_nonmutating() {
    let mut d = fixture();
    d.set_plain("filter1.cutoff", 19_000.).unwrap();
    let before = d.patch().clone();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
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
    let label = "Filter 1 cutoff frequency ruler landmark";
    h.get_by_label(label).focus();
    h.run_steps(2);
    let revision = h.state().1.edit_revision();

    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);
    assert_eq!(h.state().1.edit_revision(), revision);
    let labels = h
        .root()
        .children_recursive()
        .filter_map(|node| node.accesskit_node().label())
        .collect::<Vec<_>>();
    assert!(
        labels.iter().any(|label| {
            label.contains("pitch step by 1 semitone")
                && label.contains("upper endpoint")
                && label.contains("refusal is nonmutating")
        }),
        "endpoint refusal was not reported: {labels:?}; editor error {:?}",
        h.state().0.error
    );
    assert!(
        h.get_by_label(label).is_focused(),
        "frequency ruler lost focus after endpoint refusal"
    );

    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
    h.run_steps(3);
    assert!(
        (h.state().1.plain("filter1.cutoff").unwrap() / 19_000. - 0.5).abs() < 1e-5,
        "octave step after refusal"
    );
}

#[test]
fn filter_frequency_ruler_drag_endpoints_and_escape_restores_exactly() {
    let d = fixture();
    let before = d.patch().clone();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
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
    let rect = h
        .get_by_label("Filter 1 cutoff frequency ruler landmark")
        .rect();
    let start = rect.center();
    let end = pos2(rect.right() + rect.width(), start.y);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    assert!(h.state().1.patch()["set"].get("filter1.cutoff").is_some());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.drop_at(end);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);

    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    h.drop_at(end);
    h.run_steps(3);
    assert_eq!(h.state().1.plain("filter1.cutoff"), Some(20_000.));
    assert_eq!(h.state().1.value("filter1.cutoff"), Some(json!(1.)));

    let low = pos2(rect.left() - rect.width(), start.y);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(low);
    h.run_steps(3);
    h.drop_at(low);
    h.run_steps(3);
    assert_eq!(h.state().1.plain("filter1.cutoff"), Some(20.));
    assert_eq!(h.state().1.value("filter1.cutoff"), Some(json!(0.)));
}

#[test]
fn filter_frequency_ruler_window_blur_uses_focus_escape_rollback() {
    let d = fixture();
    let before = d.patch().clone();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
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
    let rect = h
        .get_by_label("Filter 1 cutoff frequency ruler landmark")
        .rect();
    let start = rect.center();
    let end = pos2(rect.right() + rect.width(), start.y);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    assert!(h.state().1.patch()["set"].get("filter1.cutoff").is_some());

    h.input_mut().focused = false;
    h.event(egui::Event::WindowFocused(false));
    h.run_steps(2);
    assert_eq!(h.state().1.patch(), &before);

    h.drop_at(end);
    h.run_steps(3);
    assert_eq!(
        h.state().1.patch(),
        &before,
        "releasing after focus escape must not commit the cancelled ruler drag"
    );
    h.input_mut().focused = true;
    h.event(egui::Event::WindowFocused(true));
    h.run_steps(2);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn filter_frequency_ruler_host_replacement_wins_over_open_drag() {
    let d = fixture();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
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
    let rect = h
        .get_by_label("Filter 1 cutoff frequency ruler landmark")
        .rect();
    let start = rect.center();
    let end = pos2(rect.right() + rect.width() * 0.4, start.y);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(3);
    assert!(h.state().1.patch()["set"].get("filter1.cutoff").is_some());

    h.state_mut().1.set_plain("filter1.cutoff", 8800.).unwrap();
    let replacement_patch = h.state().1.patch().clone();
    h.hover_at(pos2(end.x + 40., end.y));
    h.run_steps(2);
    h.drop_at(pos2(end.x + 40., end.y));
    h.run_steps(3);

    assert_eq!(h.state().1.patch(), &replacement_patch);
    let final_hz = h.state().1.plain("filter1.cutoff").unwrap();
    assert!(
        (final_hz - 8800.).abs() < 1e-6,
        "host replacement must survive stale ruler input: {final_hz}"
    );
}

#[test]
fn off_filter_frequency_ruler_is_disabled_and_nonmutating() {
    let mut d = fixture();
    d.set("filter1.mode", json!("off")).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 900.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| {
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
    let before = h.state().1.patch().clone();
    let node = h.get_by_label("Filter 1 cutoff frequency ruler landmark");
    assert!(node.accesskit_node().is_disabled());
    let disabled_value = node
        .accesskit_node()
        .value()
        .expect("disabled frequency ruler inspection value");
    assert!(disabled_value.contains("Frequency inspection is inactive because filter is off"));
    assert!(disabled_value.contains("octave band"));
    assert!(disabled_value.contains("nearest musical pitch is G5, 34.76 cents sharp"));
    for action in [
        egui::accesskit::Action::Increment,
        egui::accesskit::Action::Decrement,
    ] {
        assert!(
            !node.accesskit_node().data().supports_action(action),
            "disabled frequency ruler advertises {action:?}"
        );
    }
    let rect = node.rect();
    let start = rect.center();
    let end = start + vec2(rect.width() * 0.2, 0.);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(2);
    h.drop_at(end);
    h.run_steps(3);
    h.get_by_label("Filter 1 cutoff frequency ruler landmark")
        .focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().1.patch(), &before);
}

#[test]
fn playable_keybed_scrolled_controls_do_not_cover_fixed_navigation() {
    let mut h = playable_harness(vec2(1280., 260.));
    h.run_steps(4);
    let hover = pos2(300., 230.);
    h.input_mut().events.extend([
        egui::Event::PointerMoved(hover),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., -160.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(8);

    let pedal = h.get_by_label("Keybed pedal").rect();
    let oscillators = h.get_by_label("Oscillators").rect();
    assert!(
        pedal.intersects(oscillators),
        "test setup should overlap the scrolled pedal control with fixed navigation"
    );
    let overlap = pedal.intersect(oscillators);
    let click = overlap.center();
    h.input_mut().events.extend([
        egui::Event::PointerMoved(click),
        egui::Event::PointerButton {
            pos: click,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::PointerButton {
        pos: click,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(4);

    assert!(
        !h.state().0.keybed.pedal(),
        "clipped keybed control must not toggle through fixed navigation"
    );
    assert_eq!(
        h.state().0.page,
        Page::Oscillators,
        "the fixed Oscillators tab should receive the click instead"
    );
}

#[test]
fn playable_keybed_ignores_pointer_input_clipped_by_scrolling() {
    use crate::vm::forge::keybed::KeybedIntent;

    let mut h = playable_harness(vec2(1280., 260.));
    h.run_steps(4);
    let hover = pos2(300., 230.);
    h.input_mut().events.push(egui::Event::PointerMoved(hover));
    h.run_steps(1);
    for delta in [40., 80., 40.] {
        h.input_mut().events.extend([
            egui::Event::PointerMoved(hover),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., -delta),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.run_steps(8);
    }
    let c4 = h.get_by_label("White key C4 released").rect();
    assert!(
        c4.min.y < 90.,
        "test setup should scroll the key top behind the header: {c4:?}"
    );
    let clipped_press = pos2(c4.center().x, 90.);
    assert!(c4.contains(clipped_press));
    h.input_mut().events.extend([
        egui::Event::PointerMoved(clipped_press),
        egui::Event::PointerButton {
            pos: clipped_press,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    assert!(
        h.state_mut().0.take_keybed_intents().is_empty(),
        "clipped input must not trigger a hidden key"
    );
    assert_eq!(h.state().0.keybed.held_count(), 0);

    let visible_press = pos2(c4.center().x, c4.max.y - 8.);
    assert!(c4.contains(visible_press));
    h.input_mut().events.extend([
        egui::Event::PointerMoved(visible_press),
        egui::Event::PointerButton {
            pos: visible_press,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(2);
    let opening = h.state_mut().0.take_keybed_intents();
    let [KeybedIntent::NoteOn { token, key: 60, .. }] = opening.as_slice() else {
        panic!("visible lower part of the key should still open C4: {opening:?}");
    };
    h.input_mut().events.push(egui::Event::PointerButton {
        pos: visible_press,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert_eq!(
        h.state_mut().0.take_keybed_intents(),
        vec![KeybedIntent::NoteOff { token: *token }]
    );
}

#[test]
fn sync_ratio_readout_is_exact_accessible_and_nonmutating() {
    let mut h = compare_harness();
    {
        let (editor, draft) = h.state_mut();
        editor.page = Page::Mod;
        editor.set_lfo_rate_context(
            crate::vm::forge::lfo::LfoRateContext::new(
                120.,
                crate::vm::forge::lfo::LfoTransportState::Stopped,
            )
            .unwrap(),
        );
        draft.set("lfo1.sync", json!("1/4T")).unwrap();
        draft.set("lfo2.sync", json!("1/8")).unwrap();
    }
    let before_patch = h.state().1.patch().clone();
    let before_revision = h.state().1.edit_revision();
    h.run_steps(5);

    let readout = h.get_by(|node| {
        node.label()
            .is_some_and(|label| label == "synchronized LFO period ratio")
    });
    let value = readout
        .accesskit_node()
        .value()
        .expect("sync ratio readout must expose its exact accessible value");
    assert!(
        value.contains("ratio is exactly 4:3")
            && value.contains("first shared cycle is exactly 2 beats")
            && value.contains("containing 3 LFO 1 cycles and 4 LFO 2 cycles")
            && value.contains("does not modify the patch"),
        "unexpected sync ratio accessibility value: {value}"
    );
    assert_eq!(h.state().1.patch(), &before_patch);
    assert_eq!(h.state().1.edit_revision(), before_revision);
}
