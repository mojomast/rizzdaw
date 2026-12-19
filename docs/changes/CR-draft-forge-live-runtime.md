# CR-draft: extract the host-neutral Forge live runtime

## Reason

The VST3 adapter currently proves genuine Forge audio, realtime-safe prepared
patch replacement, note-ID/lane routing, sustain/panic semantics, bounded block
automation, state restore and parity evidence. Most of that behavior is not
VST3-specific, but it is private to `plugins/forge-vst3`.

A future CLAP adapter must not copy these algorithms. Copying them would create
a second instrument implementation in practice even while both adapters call
the same `ForgeNode` DSP, causing drift in note routing, state behavior,
automation ordering and realtime memory ownership.

The M6 implementation plan therefore requires a narrowly scoped extraction of
host-neutral adapter machinery before writing CLAP. The shared `ForgeNode`,
Forge DSP, recipe generation and native engine processing are not part of this
CR and must remain unchanged.

## Old behaviour

- `plugins/forge-vst3` privately implements:
  - canonical patch JSON binding through `RecipeBanks` and
    `ForgeNode::prepare`;
  - render-state/parameter-bank generations and wait-free publication;
  - 32-lane note allocation, overlapping note-ID routing, retrigger victim
    retirement, sustain deferral, all-notes-off and panic behavior;
  - conversion of ordered control/automation input into block-local live gate
    events;
  - realtime-shaped vectors with bounded capacities and dropped-event counters.
- VST3-specific FFI parsing converts host events/parameter queues into those
  internal representations.
- No public shared contract exists for another host adapter to reuse this exact
  behavior. The only available shared API is lower-level `ForgeNode` rendering.
- The native RizzDAW adapter remains separate; this CR does not force a native
  rewrite.

## New behaviour

Introduce an additive host-neutral Forge live-runtime API in an
integrator-approved shared crate/module (for example `rizz-engine::forge_live`;
the exact name and placement are integrator decisions). It should expose the
minimal contract needed by external adapters:

1. **Prepared patch/render generation**
   - owns a prepared `ForgeNode` and matching parameter values/bank;
   - can represent a renderless pre-setup generation for state restore/preset
     selection;
   - performs heavyweight construction/destruction off the audio callback.
2. **Voice/control event contract**
   - host-neutral note-on/note-off input carrying sample offset, channel,
     pitch, optional note identity and normalized velocity;
   - host-neutral sustain, all-notes-off and panic controls;
   - deterministic lane allocation and retirement behavior matching the current
     VST3 adapter bit-for-bit.
3. **Block control/automation input**
   - bounded, sample-offset control input independent of VST3
     `IParameterChanges` or CLAP events;
   - explicit ordering for same-sample controls and host events;
   - no allocation after preparation during audio processing.
4. **Live render core**
   - converts the events above into canonical `LiveEvent` gates;
   - owns block positions, frame counters and the existing bounded-vector
     realtime shape;
   - consumes transported musical anchors through the separately owned shared
     clock contract; it must not redefine clock comparison or routing-boundary
     semantics;
   - invokes the canonical `ForgeNode` renderer without modifying DSP.
5. **Parameter identity boundary**
   - canonical semantic parameter keys/order remain host-independent;
   - stable VST3 numeric IDs and future CLAP IDs stay adapter-local mappings,
     preserving existing VST3 host automation compatibility;
   - the proposed canonical-key/VST3/CLAP ID mapping is documented and frozen
     before extraction.

The initial migration should move behavior, not redesign it. Before extraction,
the Plugin-owned VST3 harness must characterize current behavior with golden
traces and retirement counters for lane allocation/reuse/choke, generation
publication/retirement, parameter mapping and same-offset event ordering. The
traces must separately cover sustain-release, wildcard/unknown note IDs,
in-block transport flags and seeks. They are the extraction compatibility
contract, not a new crate, parallel DSP implementation or RC3 dependency.

Current Plugin-owned pre-extraction evidence lives in the VST3 harness:
`golden_lane_trace_*`, `golden_same_offset_*`,
`transport_flags_are_block_scoped_and_apply_only_when_valid`,
`prepared_handoff_is_applied_on_callback_and_retired_off_callback`, the
transport-loopback bitwise cases and the machine-readable live-action rows for
sustain release, all-notes-off and panic. These are characterization fixtures;
they do not authorize extraction by themselves.

VST3 becomes a thin FFI parser/state serializer around the shared runtime.
CLAP is implemented only after the VST3 refactor proves bitwise parity. The
extraction must preserve VST3 queue interpolation semantics while leaving room
for CLAP discrete value events; CLAP `NOTE_END` is plugin-to-host voice
retirement notification, not host sustain semantics.

## Affected crates and tasks

- `rizz-engine` (or another integrator-selected shared crate) — new host-neutral
  live-runtime module/public API.
- `plugins/forge-vst3` — refactor private machinery to consume the shared API.
- future `plugins/forge-clap` — consume the same API; no copied lane/state or
  render-generation implementation.
- M1/M2 realtime and state behavior, M3 parity matrix, and M6 adapter reuse.

## Compatibility impact

No Forge DSP, recipe, voice synthesis or `ForgeNode` API change is requested.
No VST3 parameter IDs, patch JSON schema, class ID or factory preset ordering
may change. Existing saved VST3 state must restore identically.

The VST3 plugin's bitwise parity outputs, allocation counters and realtime
behavior must remain unchanged. If exact preservation is impossible for any
edge case, that edge case must be documented and approved before implementation;
silent semantic drift is release-blocking.

The native RizzDAW instrument need not migrate in the first extraction. A later
separate CR can evaluate whether native hosting should adopt the same runtime
without disrupting engine architecture.

## Checks to rerun

Before/after on the exact same source baseline:

- `cd plugins/forge-vst3 && cargo test --locked`.
- `cd plugins/forge-vst3 && FORGE_PLUGINVAL=/path/to/pluginval cargo test --locked`.
- `cargo test --locked -p rizz-engine -p rizz-dsp`.
- `cargo clippy --locked --all-targets -p rizz-engine -p rizz-dsp -p forge-vst3 -- -D warnings`.
- The full machine-readable parity report, including historical controls,
  dense automation, live destinations, key/velocity matrix, transport loop and
  process modes.
- Allocation-counter tests covering no callback allocation during prepared
  replacement, note traffic, automation, sustain/all-notes-off/panic and large
  blocks.
- Golden adapter traces and retirement counters for lane/generation behavior,
  parameter mapping, same-offset ordering, choke, sustain-release,
  wildcard/unknown note IDs, in-block transport flags and seeks, unchanged
  before/after extraction.
- Windows MSVC actual-DLL validation after any merged extraction; GNU compile
  output remains compile-only evidence.

## Status

owner-approved and implemented on `task/forge-plugin`; final integration review
remains with the PR rather than this draft. The implementation introduces
`rizz-engine::forge_live` as the shared host-neutral runtime. The VST3 crate now
keeps only VST3 ABI parsing, numeric-ID/unit metadata, stream I/O and transport
conversion, while prepared generations, lane/control conversion, bounded render
state, generation exchange, session-state codec and recipe classification are
shared. `ForgeNode` and all DSP are unchanged; native RizzDAW is intentionally
not migrated in this first extraction.
