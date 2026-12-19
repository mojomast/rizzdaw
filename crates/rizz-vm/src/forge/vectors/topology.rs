//! Patch-topology and structural-audition vectors shared by Forge hosts.

use super::DIRECT_VECTOR_EPSILON;
use crate::forge::analysis::RatePatternShape;
use crate::forge::browser::PresetBrowser;
use crate::forge::control::{Gesture, ScalarControl, ScalarTransaction};
use crate::forge::modulation::{RatePatternEdit, RouteField, destinations};
use crate::forge::{Draft, Preset, Target, json};
use serde::Serialize;
use serde_json::Value;

/// Opening patch state for a topology-aware vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TopologyVectorOpening {
    /// Canonical empty v1 patch: implicit defaults and no routes.
    Empty,
    /// Fully expanded canonical factory preset patch.
    FactoryPreset(&'static str),
}

/// Which structural interaction surface a topology vector exercises.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TopologyVectorKind {
    RoutingDepth,
    RoutingDepthStale,
    RhythmicLfo,
    PresetAudition,
    PresetBrowser,
    MacroPerformance,
}

/// One host-neutral structural or topology interaction. Scalar inputs still go
/// through `ScalarTransaction`; structural operations use the validated Draft
/// boundary rather than raw `patch_json` manipulation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum TopologyVectorInput {
    Key {
        key: &'static str,
        steps: f64,
        fine: bool,
    },
    Type {
        key: &'static str,
        text: &'static str,
    },
    Reset {
        key: &'static str,
    },
    /// Begin a scalar transaction that stays open across later topology
    /// inputs. Used to prove stale route invalidation instead of hiding the
    /// transaction inside one atomic vector step.
    BeginScalar {
        key: &'static str,
    },
    /// Apply keyboard input through the currently open scalar transaction.
    ScalarKey {
        steps: f64,
        fine: bool,
    },
    EndScalarCommit,
    EndScalarCancel,
    SetRoutePresent {
        slot: u64,
        present: bool,
    },
    CycleRoute {
        slot: u64,
        field: RouteField,
        backwards: bool,
    },
    RatePatternStarter {
        key: &'static str,
    },
    CycleRateStepLength {
        key: &'static str,
        index: usize,
        backwards: bool,
    },
    CycleRateStepRate {
        key: &'static str,
        index: usize,
        backwards: bool,
    },
    SetRatePatternContinuous {
        key: &'static str,
        continuous: bool,
    },
    AddRatePatternStep {
        key: &'static str,
    },
    RemoveRatePatternStep {
        key: &'static str,
        index: usize,
    },
    ClearRatePattern {
        key: &'static str,
    },
    WobbleRate(&'static str),
    SearchFactoryPreset {
        query: &'static str,
    },
    SetPresetBrowserQuery {
        query: &'static str,
    },
    PresetBrowserMove {
        delta: isize,
    },
    PresetBrowserSubmit,
    SelectFactoryPreset(&'static str),
    PerformanceFactoryMacro {
        preset: &'static str,
        label: &'static str,
        plain: f64,
    },
    CancelDraft,
}

/// One complete patch-topology vector. These vectors cover interactions whose
/// correctness depends on routes, pattern objects, factory preset expansion or
/// performance mappings rather than one isolated scalar default.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TopologyInteractionVector {
    pub id: &'static str,
    pub title: &'static str,
    pub kind: TopologyVectorKind,
    pub opening: TopologyVectorOpening,
    pub inputs: &'static [TopologyVectorInput],
    /// Canonical error expected from the final input, if the vector is a
    /// stale-invalidation fixture rather than a successful edit fixture.
    pub expected_input_error: Option<&'static str>,
}

use TopologyVectorInput as T;

const ROUTING_DEPTH: &[TopologyVectorInput] = &[
    T::Key {
        key: "matrix.2.depth",
        steps: 2.,
        fine: false,
    },
    T::Key {
        key: "matrix.2.depth",
        steps: -1.,
        fine: true,
    },
    T::CancelDraft,
];
const ROUTING_DEPTH_STALE: &[TopologyVectorInput] = &[
    T::BeginScalar {
        key: "matrix.2.depth",
    },
    T::ScalarKey {
        steps: 1.,
        fine: false,
    },
    T::SetRoutePresent {
        slot: 2,
        present: false,
    },
    T::EndScalarCancel,
];
const RHYTHMIC_LFO: &[TopologyVectorInput] = &[
    T::RatePatternStarter {
        key: "lfo1.pattern",
    },
    T::CycleRateStepRate {
        key: "lfo1.pattern",
        index: 1,
        backwards: false,
    },
    T::CycleRateStepRate {
        key: "lfo1.pattern",
        index: 1,
        backwards: false,
    },
    T::CycleRateStepLength {
        key: "lfo1.pattern",
        index: 0,
        backwards: false,
    },
    T::SetRatePatternContinuous {
        key: "lfo1.pattern",
        continuous: true,
    },
    T::AddRatePatternStep {
        key: "lfo1.pattern",
    },
    T::CancelDraft,
];
const PRESET_AUDITION: &[TopologyVectorInput] = &[
    T::SearchFactoryPreset {
        query: "bank:wobble genre:dubstep character:wide",
    },
    T::SelectFactoryPreset("Wobble 1/8T"),
    T::Key {
        key: "osc1.pos",
        steps: 5.,
        fine: false,
    },
    T::CancelDraft,
];
const PRESET_BROWSER: &[TopologyVectorInput] = &[
    T::SetPresetBrowserQuery {
        query: "bank:wobble",
    },
    T::PresetBrowserMove { delta: -1 },
    T::PresetBrowserMove { delta: 1 },
    T::PresetBrowserSubmit,
    T::SetPresetBrowserQuery { query: "cloud" },
    T::SelectFactoryPreset("Cloud Map"),
    T::SetPresetBrowserQuery {
        query: "character:\"wide\"",
    },
    T::CancelDraft,
];
const MACRO_PERFORMANCE: &[TopologyVectorInput] = &[
    T::WobbleRate("1/16"),
    T::PerformanceFactoryMacro {
        preset: "Wobble 1/8T",
        label: "Wobble Depth",
        plain: 0.5,
    },
    T::PerformanceFactoryMacro {
        preset: "Wobble 1/8T",
        label: "Grit",
        plain: 9.,
    },
    T::PerformanceFactoryMacro {
        preset: "Wobble 1/8T",
        label: "Vowel/Table",
        plain: 0.625,
    },
    T::CancelDraft,
];

/// Canonical topology vectors consumed by both Plugin and Rune harnesses.
pub fn topology_vectors() -> &'static [TopologyInteractionVector] {
    &[
        TopologyInteractionVector {
            id: "topology-routing-depth-override-feedback",
            title: "matrix depth override updates signed route feedback while preserving base depth",
            kind: TopologyVectorKind::RoutingDepth,
            opening: TopologyVectorOpening::FactoryPreset("Deep Diction"),
            inputs: ROUTING_DEPTH,
            expected_input_error: None,
        },
        TopologyInteractionVector {
            id: "topology-routing-depth-stale-route-invalidates",
            title: "removing a route invalidates an open depth transaction without resurrecting the override",
            kind: TopologyVectorKind::RoutingDepthStale,
            opening: TopologyVectorOpening::FactoryPreset("Deep Diction"),
            inputs: ROUTING_DEPTH_STALE,
            expected_input_error: Some("Missing Forge control"),
        },
        TopologyInteractionVector {
            id: "topology-rhythmic-lfo-pattern-edit-cancel",
            title: "rhythmic LFO pattern steps edit through the validated object boundary and cancel exactly",
            kind: TopologyVectorKind::RhythmicLfo,
            opening: TopologyVectorOpening::Empty,
            inputs: RHYTHMIC_LFO,
            expected_input_error: None,
        },
        TopologyInteractionVector {
            id: "topology-preset-search-audition-cancel",
            title: "metadata-aware preset search selects a whole audition patch, accepts a scalar override and cancels exactly",
            kind: TopologyVectorKind::PresetAudition,
            opening: TopologyVectorOpening::Empty,
            inputs: PRESET_AUDITION,
            expected_input_error: None,
        },
        TopologyInteractionVector {
            id: "topology-preset-browser-wrap-choose-cancel",
            title: "preset browser keyboard wraparound auditions factory matches, explicit choice clears search and cancel restores exactly",
            kind: TopologyVectorKind::PresetBrowser,
            opening: TopologyVectorOpening::Empty,
            inputs: PRESET_BROWSER,
            expected_input_error: None,
        },
        TopologyInteractionVector {
            id: "topology-macro-performance-feedback",
            title: "factory performance macros expose rate, depth, grit and table feedback through real patch wires",
            kind: TopologyVectorKind::MacroPerformance,
            opening: TopologyVectorOpening::FactoryPreset("Wobble 1/8T"),
            inputs: MACRO_PERFORMANCE,
            expected_input_error: None,
        },
    ]
}

/// Serializable owned form of `RouteFeedback` for machine-readable witnesses.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TopologyRouteWitness {
    pub slot: u64,
    pub source: String,
    pub via: Option<String>,
    pub destination: String,
    pub base_depth: f64,
    pub depth: f64,
    pub depth_overridden: bool,
}

/// State after one topology input. `patch` is the whole canonical draft patch;
/// these patches are small, bounded offline fixtures, not audio-thread data.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TopologyStageReport {
    pub input_index: usize,
    pub input: TopologyVectorInput,
    pub edit_revision: u64,
    pub dirty: bool,
    pub name: String,
    pub patch: Value,
    pub visual: Value,
    pub preview_bytes: Option<usize>,
    pub preview_error: Option<String>,
    pub request: Option<Value>,
    pub last_touched: Option<&'static str>,
    pub grit: Option<f64>,
    pub search_results: Vec<String>,
    pub browser: Value,
    pub routes: Vec<TopologyRouteWitness>,
}

/// Machine-readable result of replaying one topology vector.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TopologyVectorReport {
    pub vector_id: &'static str,
    pub kind: TopologyVectorKind,
    pub opening: TopologyVectorOpening,
    pub input_count: usize,
    pub patch_before: Value,
    pub patch_after: Value,
    pub stages: Vec<TopologyStageReport>,
    pub errors: Vec<String>,
}

fn opening_patch(opening: TopologyVectorOpening) -> Result<Value, String> {
    match opening {
        TopologyVectorOpening::Empty => Ok(json!({"version":1,"set":{}})),
        TopologyVectorOpening::FactoryPreset(name) => {
            let factory = rizz_dsp::forge::presets::find(name)
                .ok_or_else(|| format!("Unknown factory preset {name}"))?;
            Ok(Preset::from_factory(factory)?.patch)
        }
    }
}

fn scalar_input(draft: &mut Draft, key: &str, gesture: Gesture) -> Result<(), String> {
    let mut tx = ScalarTransaction::begin(draft, key).ok_or("Missing topology scalar control")?;
    tx.change(draft, gesture)?;
    tx.commit(draft)?;
    Ok(())
}

fn mutate_rate_pattern(
    draft: &mut Draft,
    key: &str,
    mutate: impl FnOnce(&mut RatePatternEdit) -> Result<(), String>,
) -> Result<(), String> {
    let mut pattern = draft
        .rate_pattern(key)
        .ok_or("Missing rate pattern for topology input")?;
    mutate(&mut pattern)?;
    draft.pattern(key, Some(pattern.into_value()))
}

fn apply_input(
    draft: &mut Draft,
    input: TopologyVectorInput,
    search_results: &mut Vec<String>,
    active_scalar: &mut Option<ScalarTransaction>,
    preset_browser: &mut PresetBrowser,
    factory_presets: &[Preset],
) -> Result<(), String> {
    search_results.clear();
    match input {
        T::Key { key, steps, fine } => {
            let control =
                ScalarControl::bind(draft, key).ok_or("Missing topology scalar control")?;
            scalar_input(draft, key, control.step_gesture(steps, fine))
        }
        T::Type { key, text } => scalar_input(draft, key, Gesture::Type(text.into())),
        T::Reset { key } => scalar_input(draft, key, Gesture::Reset),
        T::BeginScalar { key } => {
            if active_scalar.is_some() {
                return Err("Scalar transaction already active".into());
            }
            *active_scalar = Some(
                ScalarTransaction::begin(draft, key).ok_or("Missing topology scalar control")?,
            );
            Ok(())
        }
        T::ScalarKey { steps, fine } => {
            let tx = active_scalar
                .as_mut()
                .ok_or("No active scalar transaction")?;
            let gesture = tx.control().step_gesture(steps, fine);
            tx.change(draft, gesture).map(|_| ())
        }
        T::EndScalarCommit => active_scalar
            .take()
            .ok_or("No active scalar transaction")?
            .commit(draft)
            .map(|_| ()),
        T::EndScalarCancel => active_scalar
            .take()
            .ok_or("No active scalar transaction")?
            .cancel(draft)
            .map(|_| ()),
        T::SetRoutePresent { slot, present } => draft.set_route_present(slot, present),
        T::CycleRoute {
            slot,
            field,
            backwards,
        } => draft.cycle_route(slot, field, backwards),
        T::RatePatternStarter { key } => {
            draft.pattern(key, Some(RatePatternEdit::starter().into_value()))
        }
        T::CycleRateStepLength {
            key,
            index,
            backwards,
        } => mutate_rate_pattern(draft, key, |pattern| {
            pattern.cycle_step_length(index, backwards)
        }),
        T::CycleRateStepRate {
            key,
            index,
            backwards,
        } => mutate_rate_pattern(draft, key, |pattern| {
            pattern.cycle_step_rate(index, backwards)
        }),
        T::SetRatePatternContinuous { key, continuous } => {
            mutate_rate_pattern(draft, key, |pattern| {
                pattern.set_continuous(continuous);
                Ok(())
            })
        }
        T::AddRatePatternStep { key } => mutate_rate_pattern(draft, key, RatePatternEdit::add_step),
        T::RemoveRatePatternStep { key, index } => {
            let mut pattern = draft
                .rate_pattern(key)
                .ok_or("Missing rate pattern for topology input")?;
            if pattern.remove_step(index)? {
                draft.pattern(key, None)
            } else {
                draft.pattern(key, Some(pattern.into_value()))
            }
        }
        T::ClearRatePattern { key } => draft.pattern(key, None),
        T::WobbleRate(rate) => draft.wobble_rate(rate),
        T::SearchFactoryPreset { query } => {
            preset_browser.set_query(query);
            search_results.extend(
                preset_browser
                    .matching_indices(factory_presets)
                    .into_iter()
                    .map(|index| factory_presets[index].name.clone()),
            );
            Ok(())
        }
        T::SetPresetBrowserQuery { query } => {
            preset_browser.set_query(query);
            Ok(())
        }
        T::PresetBrowserMove { delta } => preset_browser
            .preview_move(draft, factory_presets, delta)
            .map(|_| ()),
        T::PresetBrowserSubmit => preset_browser
            .preview_key(
                draft,
                factory_presets,
                crate::forge::browser::PresetBrowseKey::Submit,
            )
            .map(|_| ()),
        T::SelectFactoryPreset(name) => {
            rizz_dsp::forge::presets::find(name)
                .ok_or_else(|| format!("Unknown factory preset {name}"))?;
            let match_index = preset_browser
                .matching_indices(factory_presets)
                .into_iter()
                .position(|index| factory_presets[index].name == name)
                .ok_or_else(|| format!("Factory preset {name} is not a visible browser row"))?;
            preset_browser
                .choose_match_named(draft, factory_presets, match_index, name)
                .map(|_| ())
        }
        T::PerformanceFactoryMacro {
            preset,
            label,
            plain,
        } => {
            let factory = rizz_dsp::forge::presets::find(preset)
                .ok_or_else(|| format!("Unknown factory preset {preset}"))?;
            let preset = Preset::from_factory(factory)?;
            let mapping = preset
                .mappings
                .iter()
                .find(|mapping| mapping.label == label)
                .ok_or_else(|| format!("Unknown performance macro {label}"))?;
            draft.performance(mapping, plain)
        }
        T::CancelDraft => {
            draft.cancel();
            Ok(())
        }
    }
}

fn routes(draft: &Draft) -> Vec<TopologyRouteWitness> {
    let mut rows = std::collections::BTreeMap::new();
    for route in draft.routes() {
        let Some(destination) = route["dest"].as_str() else {
            continue;
        };
        for feedback in draft.routes_to(destination) {
            rows.insert(
                feedback.slot,
                TopologyRouteWitness {
                    slot: feedback.slot,
                    source: feedback.source.into(),
                    via: feedback.via.map(str::to_owned),
                    destination: feedback.destination.into(),
                    base_depth: feedback.base_depth,
                    depth: feedback.depth,
                    depth_overridden: feedback.depth_overridden,
                },
            );
        }
    }
    rows.into_values().collect()
}

fn visual_witness(draft: &Draft) -> Value {
    let pattern = RatePatternShape::read(draft, 1).map(|shape| {
        json!({
            "continuous": shape.continuous,
            "steps": shape.steps.iter().map(|step| json!({
                "length": step.length,
                "length_ticks": step.length_ticks,
                "rate": step.rate,
            })).collect::<Vec<_>>(),
        })
    });
    let set = &draft.patch()["set"];
    let wire = |key: &str| set.get(key).cloned().unwrap_or(Value::Null);
    json!({
        "preset": draft.name(),
        "lfo1_pattern": pattern,
        "lfo1_sync": wire("lfo1.sync"),
        "performance": {
            "matrix_depth": draft.plain("matrix.1.depth"),
            "matrix_depth_wire": wire("matrix.1.depth"),
            "filter_drive": draft.plain("filter1.drive"),
            "filter_drive_wire": wire("filter1.drive"),
            "oscillator_position": draft.plain("osc1.pos"),
            "oscillator_position_wire": wire("osc1.pos"),
            "grit": draft.grit,
        },
        "route_depths": routes(draft).iter().map(|row| json!({
            "slot": row.slot,
            "source": row.source,
            "destination": row.destination,
            "base_depth": row.base_depth,
            "depth": row.depth,
            "overridden": row.depth_overridden,
        })).collect::<Vec<_>>(),
        "modulation_travel": destinations().iter().filter_map(|descriptor| {
            draft.modulation_travel(descriptor.key).map(|travel| json!({
                "destination": descriptor.key,
                "low": travel.low,
                "base": travel.base,
                "high": travel.high,
            }))
        }).collect::<Vec<_>>(),
    })
}

fn stage(
    draft: &Draft,
    input: TopologyVectorInput,
    input_index: usize,
    search_results: &[String],
    preset_browser: &PresetBrowser,
    factory_presets: &[Preset],
) -> TopologyStageReport {
    let preview = draft.preview().to_bounded_json();
    let request = draft.request().map(|request| {
        json!({
            "replace": request.replace,
            "body": request.body,
            "last_touched": request.last_touched,
            "grit": request.grit,
        })
    });
    let browser_status = preset_browser.status(
        preset_browser.matching_indices(factory_presets).len(),
        factory_presets.len(),
    );
    TopologyStageReport {
        input_index,
        input,
        edit_revision: draft.edit_revision(),
        dirty: draft.dirty(),
        name: draft.name().into(),
        patch: draft.patch().clone(),
        visual: visual_witness(draft),
        preview_bytes: preview.as_ref().map(Vec::len).ok(),
        preview_error: preview.err(),
        request,
        last_touched: draft.last_touched(),
        grit: draft.grit,
        search_results: search_results.to_vec(),
        browser: json!({
            "query": preset_browser.query(),
            "cursor": preset_browser.cursor(),
            "match_count": browser_status.match_count,
            "total_count": browser_status.total_count,
            "cursor_position": browser_status.cursor_position,
        }),
        routes: routes(draft),
    }
}

/// Replay one topology vector against the canonical draft model.
pub fn replay_topology_vector(
    vector: &TopologyInteractionVector,
    target: Target,
) -> Result<TopologyVectorReport, String> {
    let patch = opening_patch(vector.opening)?;
    let mut draft = Draft::new(target, patch)?;
    let patch_before = draft.patch().clone();
    let mut stages = Vec::new();
    let mut errors = Vec::new();
    let mut search_results = Vec::new();
    let mut active_scalar = None;
    let mut preset_browser = PresetBrowser::new();
    let factory_presets = rizz_dsp::forge::presets::ALL
        .iter()
        .map(Preset::from_factory)
        .collect::<Result<Vec<_>, _>>()?;
    for (input_index, input) in vector.inputs.iter().copied().enumerate() {
        let result = apply_input(
            &mut draft,
            input,
            &mut search_results,
            &mut active_scalar,
            &mut preset_browser,
            &factory_presets,
        );
        stages.push(stage(
            &draft,
            input,
            input_index,
            &search_results,
            &preset_browser,
            &factory_presets,
        ));
        if let Err(input_error) = result {
            errors.push(format!("input {input_index}: {input_error}"));
            break;
        }
    }
    Ok(TopologyVectorReport {
        vector_id: vector.id,
        kind: vector.kind,
        opening: vector.opening,
        input_count: vector.inputs.len(),
        patch_before,
        patch_after: draft.patch().clone(),
        stages,
        errors,
    })
}

fn error(vector: &TopologyInteractionVector, message: impl Into<String>) -> String {
    format!("{}: {}", vector.id, message.into())
}

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= DIRECT_VECTOR_EPSILON
}

/// Replay and compare one topology vector with its canonical structural,
/// preview, feedback and cancellation expectations.
pub fn validate_topology_vector(
    vector: &TopologyInteractionVector,
    target: Target,
) -> Result<TopologyVectorReport, String> {
    let report = replay_topology_vector(vector, target)?;
    match vector.expected_input_error {
        Some(expected)
            if !report
                .errors
                .iter()
                .any(|input_error| input_error.contains(expected)) =>
        {
            return Err(error(
                vector,
                format!(
                    "missing expected input error {expected:?}: {:?}",
                    report.errors
                ),
            ));
        }
        None if !report.errors.is_empty() => {
            return Err(error(
                vector,
                format!("unexpected topology input errors: {:?}", report.errors),
            ));
        }
        _ => {}
    }
    if report.stages.len() != vector.inputs.len() {
        return Err(error(vector, "not all topology inputs replayed"));
    }
    match vector.kind {
        TopologyVectorKind::RoutingDepth => {
            let first = &report.stages[0];
            let second = &report.stages[1];
            let first_route = first
                .routes
                .iter()
                .find(|row| row.destination == "osc1.pos")
                .ok_or_else(|| error(vector, "missing first route feedback"))?;
            let second_route = second
                .routes
                .iter()
                .find(|row| row.destination == "osc1.pos")
                .ok_or_else(|| error(vector, "missing second route feedback"))?;
            if !first_route.depth_overridden
                || !second_route.depth_overridden
                || first_route.depth <= second_route.depth
                || !close(first_route.base_depth, second_route.base_depth)
            {
                return Err(error(
                    vector,
                    format!(
                        "depth feedback mismatch: {:?} then {:?}",
                        first_route, second_route
                    ),
                ));
            }
            let wire = second.patch["set"]["matrix.2.depth"]
                .as_f64()
                .ok_or_else(|| error(vector, "matrix depth override is implicit"))?;
            let plain = rizz_dsp::forge::params::V1::get("matrix.2.depth")
                .and_then(|descriptor| descriptor.denormalize(wire))
                .ok_or_else(|| error(vector, "matrix depth wire is invalid"))?;
            if !close(plain, second_route.depth) {
                return Err(error(
                    vector,
                    format!(
                        "effective depth {plain} does not match feedback {}",
                        second_route.depth
                    ),
                ));
            }
            let cancelled = report
                .stages
                .last()
                .ok_or_else(|| error(vector, "missing routing cancel stage"))?;
            if cancelled.patch != report.patch_before
                || cancelled.dirty
                || report.patch_after != report.patch_before
            {
                return Err(error(
                    vector,
                    "routing depth cancellation did not restore the opening patch",
                ));
            }
        }
        TopologyVectorKind::RoutingDepthStale => {
            let before_remove = &report.stages[1];
            let removed = &report.stages[2];
            let terminal = &report.stages[3];
            if before_remove.patch["set"].get("matrix.2.depth").is_none()
                || !before_remove
                    .routes
                    .iter()
                    .any(|row| row.slot == 2 && row.depth_overridden)
            {
                return Err(error(
                    vector,
                    "open depth transaction did not create the expected override",
                ));
            }
            if removed.routes.iter().any(|row| row.slot == 2)
                || removed.patch["set"].get("matrix.2.depth").is_some()
                || terminal.patch != removed.patch
            {
                return Err(error(
                    vector,
                    "stale cancellation changed the patch after route removal",
                ));
            }
        }
        TopologyVectorKind::RhythmicLfo => {
            let edited = &report.stages[report.stages.len() - 2];
            let final_stage = report
                .stages
                .last()
                .ok_or_else(|| error(vector, "missing final stage"))?;
            let pattern = &edited.patch["set"]["lfo1.pattern"];
            let steps = pattern["steps"].as_array();
            if pattern["mode"] != json!("continuous")
                || steps.is_none_or(|steps| steps.len() != 5)
                || pattern["steps"][0]["length"] != json!("1/2D")
                || pattern["steps"][1]["rate"] != json!("1/8T")
            {
                return Err(error(
                    vector,
                    format!("edited rate pattern mismatch: {pattern}"),
                ));
            }
            if final_stage.patch != json!({"version":1,"set":{}})
                || final_stage.edit_revision <= edited.edit_revision
                || final_stage.dirty
            {
                return Err(error(
                    vector,
                    "rhythmic LFO cancellation did not restore the opening patch",
                ));
            }
        }
        TopologyVectorKind::PresetAudition => {
            let search = &report.stages[0];
            if !search
                .search_results
                .iter()
                .any(|name| name == "Wobble 1/8T")
            {
                return Err(error(
                    vector,
                    format!(
                        "metadata search did not find Wobble 1/8T: {:?}",
                        search.search_results
                    ),
                ));
            }
            let selected = &report.stages[1];
            if selected.name != "Wobble 1/8T"
                || selected.patch["preset"] != json!("Wobble 1/8T")
                || selected
                    .request
                    .as_ref()
                    .is_none_or(|request| request["replace"] != json!(true))
                || selected.preview_bytes.is_none()
            {
                return Err(error(
                    vector,
                    "preset selection did not produce a replaceable bounded preview",
                ));
            }
            let edited = &report.stages[2];
            if edited.patch["set"].get("osc1.pos").is_none() {
                return Err(error(vector, "post-selection oscillator override missing"));
            }
            let final_stage = &report.stages[3];
            if final_stage.patch != json!({"version":1,"set":{}})
                || final_stage.dirty
                || final_stage.edit_revision <= edited.edit_revision
            {
                return Err(error(
                    vector,
                    "preset audition cancellation did not restore the opening patch",
                ));
            }
        }
        TopologyVectorKind::PresetBrowser => {
            let query = &report.stages[0];
            if query.browser["query"] != json!("bank:wobble")
                || query.browser["match_count"].as_u64().unwrap_or(0) < 2
            {
                return Err(error(
                    vector,
                    format!("preset browser query witness mismatch: {}", query.browser),
                ));
            }
            let backwards = &report.stages[1];
            if backwards.name != "Night Crane"
                || backwards.browser["cursor_position"] != backwards.browser["match_count"]
                || backwards.preview_bytes.is_none()
            {
                return Err(error(
                    vector,
                    format!(
                        "previous-without-cursor did not audition the last match: {} / {}",
                        backwards.name, backwards.browser
                    ),
                ));
            }
            let forwards = &report.stages[2];
            if forwards.name != "Wobble 1/8T"
                || forwards.browser["cursor_position"] != json!(1)
                || forwards.preview_bytes.is_none()
            {
                return Err(error(
                    vector,
                    format!(
                        "next did not wrap to the first match: {} / {}",
                        forwards.name, forwards.browser
                    ),
                ));
            }
            let submitted = &report.stages[3];
            if submitted.name != "Wobble 1/8T"
                || submitted.edit_revision <= forwards.edit_revision
                || submitted
                    .request
                    .as_ref()
                    .is_none_or(|request| request["replace"] != json!(true))
            {
                return Err(error(
                    vector,
                    "submit did not audition the current wrapped match",
                ));
            }
            let requeried = &report.stages[4];
            if requeried.name != "Wobble 1/8T"
                || requeried.browser["query"] != json!("cloud")
                || !requeried.browser["cursor"].is_null()
                || requeried.edit_revision != submitted.edit_revision
            {
                return Err(error(
                    vector,
                    format!(
                        "query edit did not reset browsing without mutating the patch: {} / {}",
                        requeried.name, requeried.browser
                    ),
                ));
            }
            let chosen = &report.stages[5];
            if chosen.name != "Cloud Map"
                || chosen.browser["query"] != json!("")
                || !chosen.browser["cursor"].is_null()
                || chosen.preview_bytes.is_none()
            {
                return Err(error(
                    vector,
                    format!(
                        "explicit choice did not select Cloud Map and clear browsing: {} / {}",
                        chosen.name, chosen.browser
                    ),
                ));
            }
            let exact = &report.stages[6];
            if exact.browser["query"] != json!("character:\"wide\"")
                || exact.browser["match_count"] != json!(1)
                || exact.browser["total_count"] != json!(128)
                || exact.edit_revision != chosen.edit_revision
            {
                return Err(error(
                    vector,
                    format!(
                        "quoted exact metadata query did not isolate Parade Float without mutating the patch: {}",
                        exact.browser
                    ),
                ));
            }
            let cancelled = &report.stages[7];
            if cancelled.patch != json!({"version":1,"set":{}})
                || cancelled.dirty
                || cancelled.edit_revision <= chosen.edit_revision
                || report.patch_after != json!({"version":1,"set":{}})
            {
                return Err(error(
                    vector,
                    "preset browser cancellation did not restore the opening patch",
                ));
            }
        }
        TopologyVectorKind::MacroPerformance => {
            let final_stage = &report.stages[report.stages.len() - 2];
            if final_stage.patch["set"]["lfo1.sync"] != json!("1/16")
                || !close(final_stage.grit.unwrap_or_default(), 0.5)
                || final_stage.last_touched != Some("osc1.pos")
            {
                return Err(error(
                    vector,
                    format!(
                        "macro final state mismatch: sync {:?}, grit {:?}, last {:?}",
                        final_stage.patch["set"].get("lfo1.sync"),
                        final_stage.grit,
                        final_stage.last_touched
                    ),
                ));
            }
            for (key, expected) in [
                ("matrix.1.depth", 0.5),
                ("filter1.drive", 9.),
                ("osc1.pos", 0.625),
            ] {
                let wire = final_stage.patch["set"][key]
                    .as_f64()
                    .ok_or_else(|| error(vector, format!("missing macro wire {key}")))?;
                let plain = rizz_dsp::forge::params::V1::get(key)
                    .and_then(|descriptor| descriptor.denormalize(wire))
                    .ok_or_else(|| error(vector, format!("invalid macro wire {key}")))?;
                if !close(plain, expected) {
                    return Err(error(
                        vector,
                        format!("{key} plain mismatch: got {plain}, expected {expected}"),
                    ));
                }
            }
            if !final_stage.routes.iter().any(|row| {
                row.slot == 1
                    && row.source == "lfo1"
                    && row.destination == "filter1.cutoff"
                    && row.depth_overridden
                    && close(row.depth, 0.5)
            }) {
                return Err(error(
                    vector,
                    format!(
                        "macro depth route feedback missing: {:?}",
                        final_stage.routes
                    ),
                ));
            }
            if final_stage
                .request
                .as_ref()
                .is_none_or(|request| request["grit"] != json!(0.5))
            {
                return Err(error(vector, "macro Grit request witness missing"));
            }
            let cancelled = report
                .stages
                .last()
                .ok_or_else(|| error(vector, "missing macro cancel stage"))?;
            if cancelled.patch != report.patch_before
                || cancelled.dirty
                || report.patch_after != report.patch_before
            {
                return Err(error(
                    vector,
                    "macro performance cancellation did not restore the opening patch",
                ));
            }
        }
    }
    if report
        .stages
        .iter()
        .any(|stage| stage.preview_bytes.is_none())
    {
        return Err(error(
            vector,
            "a topology stage could not serialize a bounded preview",
        ));
    }
    Ok(report)
}

/// Machine-readable witness that structural edits cannot be Applied through a
/// stale host target. This is a shared fixture rather than a user-input vector:
/// consumers still own actual document replacement, Undo and publication.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StaleApplyFixtureReport {
    pub opening_patch: Value,
    pub edited_patch: Value,
    pub stale_revision_error: String,
    pub foreign_patch_error: String,
    pub dirty_preserved: bool,
}

/// Build and validate the shared stale-Apply refusal fixture against real
/// native-slot state. The structural draft edit uses both a matrix depth wire
/// and a rate-pattern object so the fixture is topology-aware rather than a
/// single scalar regression.
pub fn validate_stale_apply_fixture(target: Target) -> Result<StaleApplyFixtureReport, String> {
    use rizz_core::{NativeInstrumentSlot, Rgb, Track};

    let factory = rizz_dsp::forge::presets::find("Wobble 1/8T")
        .ok_or("Missing Wobble 1/8T factory preset")?;
    let patch_json = factory.patch_json();
    let track = Track::new(target.track, "Forge bass", Rgb::new(30, 180, 200))
        .with_native_instrument(Some(NativeInstrumentSlot {
            id: target.slot,
            enabled: true,
            patch_json: patch_json.clone(),
        }));
    let mut editor = crate::forge::editor::SlotEditor::open(&track, target.revision)?;
    let opening_patch = editor.draft().patch().clone();

    editor.draft_mut().set_plain("matrix.1.depth", 0.5)?;
    let mut pattern = RatePatternEdit::starter();
    pattern.cycle_step_rate(1, false)?;
    editor
        .draft_mut()
        .pattern("lfo1.pattern", Some(pattern.into_value()))?;
    let edited_patch = editor.draft().patch().clone();

    let stale_revision_error = editor
        .apply_request(&track, target.revision + 1)
        .err()
        .ok_or("Stale revision Apply unexpectedly validated")?;
    if !stale_revision_error.contains("revision") {
        return Err(format!(
            "stale revision Apply failed for the wrong reason: {stale_revision_error}"
        ));
    }

    let changed_patch = json!({"version":1,"set":{"osc1.pos":0.25}}).to_string();
    let changed_track = Track::new(target.track, "Forge bass", Rgb::new(30, 180, 200))
        .with_native_instrument(Some(NativeInstrumentSlot {
            id: target.slot,
            enabled: true,
            patch_json: changed_patch,
        }));
    let foreign_patch_error = editor
        .apply_request(&changed_track, target.revision)
        .err()
        .ok_or("Foreign patch Apply unexpectedly validated")?;
    if !foreign_patch_error.contains("patch changed") {
        return Err(format!(
            "foreign patch Apply failed for the wrong reason: {foreign_patch_error}"
        ));
    }
    if !editor.draft().dirty() {
        return Err("stale Apply refusal discarded the local draft".into());
    }

    Ok(StaleApplyFixtureReport {
        opening_patch,
        edited_patch,
        stale_revision_error,
        foreign_patch_error,
        dirty_preserved: editor.draft().dirty(),
    })
}
