# U03 · Multiband crossover graph and per-band telemetry (#125)

Status: U03 UI integration note for RE2 / lead. No DSP, ParamBlock, engine or
schema contract changed.

## What the Studio graph shows today

* The shared `workspace_ui::multiband` view is mounted in the tall Devices
  pedal (`studio/fx.rs`, `Rune Studio` with `workspace-experimental`) and is
  built from the real `BuiltinKind::Multiband` slot parameters `low_hz`
  (`40..800 Hz`) and `high_hz` (`1000..12000 Hz`), the document revision and
  the controller render sample rate.
* Crossover values are clamped in the UI/controller path to the real
  descriptor bounds, strict one-semitone ordering and `min(descriptor max,
  sample_rate / 2)`. Existing `low_hz`/`high_hz` knobs, band selector and
  per-band controls remain mounted unchanged and stay in sync through the
  same document parameters.
* `MultibandModel::gain_reduction` is supplied as `[None, None, None]`.
  The component renders the existing honest no-data state (`low no data`,
  `mid no data`, `high no data`). No estimate, zero-fill or fake meter is
  shown.

## Telemetry request for RE2 (not implemented in U03)

Authentic per-band gain reduction is not exposed by the current processor or
engine. `crates/rizz-dsp/src/multiband.rs` computes `gr` per band per sample
inside `Effect::frame`, and `Device<E, N>` only returns audio samples through
`Processor::process`. There is no per-device measurement mailbox in the
public engine contract for multiband (unlike the compressor's existing gain-
reduction meter path, if/when wired for Studio).

If processed-band measurements are to be shown in the graph, RE2 / DSP
owners should decide and implement the producer side first:

1. A real per-band gain-reduction reading (signed dB, low/mid/high) measured
   from the processor's actual applied gain — not inferred from input level,
   threshold or ratio.
2. Defined semantics for bypass / band bypass / solo / makeup / automation
   and for engine plan swaps and seeks.
3. A non-blocking, allocation-free publication path (per block, off the
   audio thread) and a truthful freshness/availability state.
4. A controller or engine query surface that the UI can read without
   changing frozen `rizz-core` contracts. Coordinate any contract change
   through the CR process.

The shared component already accepts exactly three `Option<f32>` readings
per band; when authentic readings are available the Studio adapter should
map them into `MultibandModel::gain_reduction`, keeping `None` wherever a
measurement is unavailable.

## Shared boundary touched

* `workspace_ui/multiband.rs` is the shared component; `MultibandHost::
  multiband_model` now returns an owned `Option<MultibandModel>` so the Studio
  adapter and preview can compute/store truth without a borrow. `MultibandModel`
  carries explicit per-crossover descriptor bounds, and drags speak
  `BeginGesture` / `SetCrossover` / `EndGesture` / `CancelGesture` intents.
* `experimental/workspace-ui-preview/src/main.rs` only updates its fixture
  fields and `MultibandHost` impl to match; harness tests were not edited.
* `studio/workspace.rs` adds one `fx::interrupt_multiband(s)` call in the
  existing workspace interrupt path.

## Verification for this slice

Tests added (not run by UI01-C; lead runs the single heavy compilation):

* `studio/fx.rs` — `multiband_graph_binds_real_crossovers_with_one_undo_and_truthful_telemetry`,
  `multiband_keyboard_and_exact_entry_use_real_bounds_and_stale_guards`,
  `multiband_crossovers_save_and_cold_reopen`,
  `multiband_graph_drag_preserves_automation_lane_ownership`.
* `controller/fx.rs` — `multiband_crossovers_reach_plan_params_offline_audio_and_keep_automation`.
* `workspace_ui/multiband.rs` — `processor_bounds_nyquist_and_ordering_limit_crossovers`,
  `drag_is_one_bracketed_gesture_and_cancel_never_writes_a_value`,
  `exact_entry_validates_processor_range_and_cancels_on_stale_revision`.
