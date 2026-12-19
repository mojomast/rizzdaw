# Forge external plugin integration

This document is the architecture audit, dependency decision and parity
contract for the independently distributable Forge instrument. It is a living
integration contract, not a claim that every milestone is complete.

## Baseline and ownership

The implementation branch is `task/forge-plugin`, based on
`origin/task/windows-rune-nl1` (`6196a06e`). Branch inspection showed that this
baseline contains both `origin/preview/next-level-nl1` (`405340f3`) and
`origin/task/rune-forge-draft` (`f1b6776c`). `origin/task/T-277-nl-v13`
(`3f1eaaee`) is not an ancestor of the baseline and is experimental optimization
work; it is intentionally not promoted here. `main` does not contain the current
Forge implementation.

The work is isolated in `plugins/forge-vst3`, a separate Cargo workspace with
path dependencies on the canonical crates. It does not add VST3 dependencies to
the native DAW workspace. Shared-engine changes are deliberately narrow and are
limited to `rizz-dsp` / `rizz-engine`; no integrator-owned workspace root files,
`rizz-core` contracts, scripts or lockfile are edited.

## Dependency decision

The adapter uses the `vst3 = "=0.3.0"` crate directly. Rationale:

- the repository already has a direct-VST3 ABI precedent in
  `test-support/rizz-vst3-fixture`;
- the crate exposes the required COM/VST3 interfaces without introducing a
  second plugin framework or rendering abstraction;
- the crate is MIT OR Apache-2.0 licensed and intentionally does not hide the
  unsafe host contract behind another opinionated runtime;
- the plugin workspace remains independent, so this dependency does not affect
  the native DAW.

Framework tradeoff: `nih-plug` is permissively licensed (ISC) and attractive
for a future shared VST3/CLAP/standalone surface, but upstream currently
describes the framework as maintenance-mode and its declarative parameter model
would be a second framework layer around an already registry-driven engine.
Direct VST3 is therefore the narrower M1 adapter. This does not prevent a later
CLAP adapter; CLAP must consume the same shared runtime rather than fork DSP.

Licensing/distribution evidence: Steinberg's current VST3 developer portal
states that VST3 SDK 3.8+ is MIT licensed, permits commercial binary
distribution without fees or signing, and makes trademark/logo usage optional
but subject to Steinberg usage rules. The Rust bindings themselves are MIT OR
Apache-2.0. This supports independent commercial distribution; release packaging
must still include required copyright/license notices and use any VST trademark
or logo only according to Steinberg's rules. `pluginval` is GPLv3, but it is a
separate validation executable rather than linked or distributed plugin code,
so using it as a test tool does not copyleft Forge.

References checked:
<https://steinbergmedia.github.io/vst3_dev_portal/pages/VST+3+Licensing/VST3+License.html>,
<https://github.com/coupler-rs/vst3-rs>, <https://github.com/robbert-vdh/nih-plug>,
and <https://github.com/Tracktion/pluginval>.

`libloading = "=0.8.9"` (ISC) is used in tests to load the actual built Linux
shared object and on Unix in production to resolve libX11 only when a host
attaches an X11 editor view. This keeps the audio plugin loadable on headless
or non-X11 installations; it is not a GUI framework dependency.

## Single-source Forge architecture

There is only one Forge synthesizer implementation. The plugin does not vendor,
copy, fork or reimplement oscillator, filter, envelope, LFO, matrix, voice,
preset or patch DSP.

```text
rizz-dsp Forge DSP / parameter descriptors / presets
        +
rizz-engine canonical patch binding + ForgeNode rendering/voice runtime
        +
rizz-engine::forge_live host-neutral adapter machinery
        |
        +-- native RizzDAW adapter (existing; not yet migrated)
        +-- plugins/forge-vst3 (thin host adapter)
        +-- future CLAP/standalone adapters
```

The VST3 crate owns only:

- VST3 factory, component, processor, controller and MIDI-mapping ABI;
- host bus validation and stereo buffer adaptation;
- VST3 event-list and parameter-queue parsing into host-neutral events;
- VST3 parameter IDs, unit metadata and host formatting;
- VST3 stream read/write around the shared session-state codec;
- transport/sample-position conversion feeding into the shared runtime.

`rizz-engine::forge_live` owns the host-neutral machinery: canonical patch
preparation, coupled render/parameter generations, wait-free publication and
retirement, lane allocation/note-ID routing, sustain/all-notes-off/panic
conversion, bounded block automation, session-state encode/decode and recipe
identity validation. It invokes the canonical `ForgeNode`; it is not a second
renderer or DSP implementation. `ForgeNode` consumes lane gates through the
same voice manager and rendering path used for compiled scores. Transport jumps
in live mode feed modulation positions but do not chase or silently retire live
voices. Pitch bend is applied in the shared voice manager so native and
external adapters use the same pitch path.

## Stable host parameter contract

Host automation IDs are append-only and are never derived from dense plan-local
`ParamId` values or registry ordering. The initial map is:

| Host ID | Canonical key / adapter control | Status |
| --- | --- | --- |
| `0x46470001` | `filter1.cutoff` | active |
| `0x46470002` | `filter2.cutoff` | active |
| `0x46470003` | `osc1.pos` | active |
| `0x46470004` | `osc2.pos` | active |
| `0x46470005` | `osc1.level` | active |
| `0x46470006` | `osc2.level` | active |
| `0x46470007` | `glide.time` | active |
| `0x46470101` | Mod wheel performance input | active |
| `0x46470102` | Channel pressure performance input | active |
| `0x46470103` | Pitch bend performance input, normalized center | active |
| `0x46470104` | Sustain pedal switch | active |
| `0x46470105` | MIDI all-notes-off momentary action, normal release | active |
| `0x46470106` | MIDI all-sound-off / panic momentary action | active |
| `0x46470107` | Factory program selector, immutable canonical preset list | active |

There are no tombstones yet. Retiring or replacing any control requires an
append-only entry here and a regression test proving old IDs keep their prior
behavior. `IRemapParamID` explicitly maps every currently stable Forge ID back
to itself when a host replaces an earlier Forge instance with this class, so
compatible upgrade automation can retain the same IDs; foreign class IDs and
unknown parameter IDs reject without a mapping. The first seven entries
intentionally cover only destinations that
are live in the canonical Forge matrix today. The full 394-key registry is not
yet exposed; exposing unimplemented keys would violate the rule that no host
control may silently do nothing.

The factory program selector is a stepped list/program-change parameter, not a
continuous control. Its stable ID, program list, manual selection, preset
exchange and state recall remain, but its `kCanAutomate` flag is withdrawn:
hosts must not infer that structural program replacement is an automatable
continuous or deterministic offline-render control. Controller-thread selection
prepares a complete canonical patch replacement off the audio callback. Each
replacement generation couples the render state with its own parameter bank:
the controller sees the new bank as soon as preparation is published, while
audio adopts the render/bank pair at a block boundary. Automation writeback
remains captured with the generation that received the queued points and cannot
reach the replacement bank; unqueued parameters are not written back at all.

For compatibility tolerance only, processor-side queue-only program points are
still accepted if a host nevertheless emits the stable ID (for example from an
old saved lane). They are stepped structural requests, not continuous control
values: the audio lane records only the newest valid value and reserves a
structural ordering sequence with atomics. A bounded control worker polls that
request and prepares the canonical factory replacement off the audio callback
through the same `GenerationExchange` used by controller selection and session
restore. Newer structural requests supersede older unpublished preparations
regardless of lock acquisition order; stale preparations cannot overwrite a
newer completed selection. A queue point for the already selected factory
program is not a parameter value change and is a no-op; explicit controller
reselection remains a reload. Queue-only program replacement is therefore
eventual and block boundary ordered, not sample accurate. Scalar automation
received before a replacement is published belongs to the outgoing generation
and is not migrated; hosts requiring exact program-versus-automation ordering
must use explicit controller/state transactions rather than inferring
cross-queue sample order. This fallback is compatibility tolerance, not a
deterministic host-automation promise. The matching `IUnitInfo` program list
exposes all canonical factory presets as immutable programs; modified patches
remain self-contained component/session state.

## Real-time contract

The audio callback is bounded and allocation-free. It must not perform heap
allocation/deallocation, blocking locks, filesystem access, network access,
logging, panics or unbounded work.

Current implementation rules:

- event and automation queues have fixed maximum counts and preallocated
  backing vectors;
- queue overflow increments a bounded drop counter rather than allocating;
- event-to-lane conversion uses fixed arrays and bounded scans;
- `ForgeNode` resources are constructed in `setupProcessing`, state restore,
  controller preset selection or the bounded queue-only program worker, never
  in the audio callback. The audio lane's program request is limited to atomic
  sequence/request publication; all sleeping, polling and preparation stays on
  the control worker;
- the audio callback owns its active render/parameter generation and never
  takes a mutex. Control operations publish fully prepared replacement
  generations through bounded atomic ownership handoff; the previous generation
  is moved to a bounded retirement ring and destroyed later on a control
  thread. The callback moves the shared parameter-bank ownership bitwise and
  does not clone or drop its allocation;
- live rendering does not sort or scan the compiled-score prefix on transport
  jumps;
- no file, network or logging calls exist in the processor path.

The allocator-guard test covers the audio callback with simultaneous note,
scalar automation and queue-only program input, including application of a
prepared handoff. The machine-readable parity report additionally records
`callback_allocation_measurements` for note traffic with scalar automation,
factory-program compatibility queue input, sustain/panic action parameters,
zero-frame parameter flushes and a 4096-frame render. Each row counts
same-thread allocator calls inside one actual VST3 `process` callback after
setup/input construction and before teardown; the expected count is zero. A
teardown test verifies the retired state remains queued during the callback and
is reclaimed by control-thread termination. This is necessary evidence but not
a substitute for external host stress validation or for measurements of any
future deterministic program-transition implementation.

Release-mode parity evidence also includes repeated offline-export rows for the
representative factory-preset set. Each row renders one second of eight-voice
audio through the actual VST3 ABI in offline mode, rewinds the supplied host
transport to zero and repeats the render four times in one instance with a
processing-state reset between repeats. The rows report cold-first and warm
repeat wall times, realtime-speed factors and output fingerprints. File writing,
host project management and target-machine realtime guarantees are outside the
measurement; fingerprints are evidence about initial-generation/post-reset
render state, not a replacement for the bitwise parity matrix or real REAPER
repeat-bounce checks. In the current Linux measurements the cold-versus-warm
output difference is confined to the first 47 samples, consistent with the
canonical bounded one-millisecond reset transition; the rows report first/count
fields rather than hiding that distinction.

`factory_program_preparation_measurements` separately records complete forward
cold and reverse warm factory-catalog selection passes through the actual VST3
controller path. The rows include per-program and total wall time plus gross
process RSS before/after each pass. They quantify the current adapter's
independent per-instance recipe-bank warming cost; they do not claim
process-shared artifacts, deterministic program automation or target-machine
latency guarantees.

`release_tail_measurements` scans actual release-mode VST3 output for up to 32
seconds after a one-second note is released across the same representative
factory-preset set, plus one patch variant with normalized `env1.release`
forced to its maximum.
Rows report the fixed host tail declaration, exact-zero tail duration, nonzero
channel-sample counts and maximum magnitudes after 20/30 seconds. They
characterize whether the current declaration is sufficient for those measured
presets. The adapter currently uses the default no-op insert hook, while
canonical ENV1 release is clamped to twenty seconds, so the fixed declaration
is derived from the canonical voice bound rather than these samples alone. The
rows are not a psychoacoustic threshold or a dynamic-tail implementation.

## Parity contract

Parity means same input contract, same canonical implementation, bit-identical
output unless a documented host-boundary conversion legitimately differs.

The initial executable contract is:

1. use the canonical factory preset `Wobble 1/8T` expanded through
   `RecipeBanks::bind`;
2. use one sample rate, one tempo, one transport position stream and one
   sample-accurate live-note sequence in both renderers;
3. leave automatable controls untouched after initialization;
4. quantize normalized host controls through the same `f32` DSP representation
   used by canonical patch binding;
5. render through the actual plugin ABI and directly through `ForgeNode`;
6. compare stereo `f32` output bitwise.

The current suite implements this contract for a live note at 48 kHz and a
factory-catalog matrix covering every canonical preset. Each matrix case uses
the deterministic midpoint of that preset's key range, cycles velocities
0.25/0.5/0.75/1.0 and rotates through 44.1, 48, 88.2, 96 and 192 kHz. The
first case covers fresh activation; subsequent cases intentionally reuse one
instance through processing teardown/reactivation and compare against the same
canonical live reset in the reference node. The original five historical
256-frame control tuples are retained additively in a separate fresh-instance
batch with distinct report names. The suite also checks bit-identical
output across variable block sizes and emits a machine-readable report at
`plugins/forge-vst3/target/forge-parity-report.json`. The report includes the
source commit, dirty-tree flag, runtime/registry/preset fingerprints, matrix
coverage metadata, supported and unsupported parameter classifications, the
bitwise audio results, compatibility coverage and a clearly-labelled debug-only
adapter-overhead measurement. Transport-loop rows are indexed as
`transport_loopback_{case_index}_3x64_48k`; consumers must not treat those
indexed compatibility names as preset names. Future M3 work must expand the
remaining matrix over broader modulation routings, note expression and
further transport-loop edge cases, with release-performance evidence.
A parity failure is release blocking unless it is explicitly classified as a
host-boundary representation difference and the conversion is tested.

## Current milestone status

Implemented and covered by the embedded host harness:

- loadable Unicode-aware `IPluginFactory3` factory metadata and stable class ID;
- stereo output, event input and instrument category metadata;
- actual built `.so` loading through `GetPluginFactory`;
- crash-isolated native-host scan identifying one stereo instrument class;
- actual bundle rendering through RizzDAW's native VST3 instrument host;
- deterministic distributable bundle staging with canonical
  `Contents/Resources/moduleinfo.json` matching the Unicode-aware factory
  metadata;
- genuine Forge DSP output, not a placeholder oscillator;
- sample-accurate note-on/off conversion, velocity, distinct note-ID overlap,
  release tails, sustain, all-notes-off release and all-sound-off panic behavior;
- golden host-neutral lane/generation traces: overlapping positive note IDs,
  ignored positive unknown IDs, negative/wildcard same-key fallback, oldest-lane
  choke with exactly one retirement, sustain-release/retrigger ordering,
  same-offset control-before-host ordering, same-offset automation queue order,
  piecewise-linear normalized interpolation, exact generation-retirement slot
  counts, block-scoped transport-validity flags and continuous/seek/loopback
  positions treated as distinct cases;
- block-size-independent rendering across uniform 32-1024 sample blocks and
  irregular changing block sizes;
- pitch bend through the shared voice path;
- tempo-sensitive host transport feeding and bitwise host project-position parity;
- realtime, prefetch and offline processing smoke coverage, with explicit
  `IPrefetchableSupport` advertisement for hosts that negotiate prefetch;
- 44.1, 48, 88.2, 96 and 192 kHz smoke coverage, including repeated
  reconfiguration of one instance;
- multiple independent instances;
- self-contained session patch/parameter save and reload, including renamed-or-
  removed preset references, active/processing `IComponent::setState` restore
  through prepared replacement, explicit whole-field/partial/malformed envelope
  classification, rejection of invalid/oversized state, preservation of the
  serialized state and bitwise active render after rejection, and bit-exact
  implicit-versus-explicit `Basic` defaults with both oscillators active;
- harness-level standard `.vstpreset` container exchange: the documented
  header, canonical cross-platform class ID and chunk list carry
  component/controller chunks, the SDK restore sequence loads them into a
  fresh compiled instance with bit-exact audible output, malformed component
  state rejects without mutation, and checked-in Linux-authored `Rain Chain`
  plus legacy `Flood Lock` preset fixtures are consumed as cross-platform
  restoration artifacts. Harness-level `Flood Lock` restoration must be
  bit-exact against both exact and legacy session-state rendering, and
  malformed preset-container structure/component payload mutations must reject
  without partial mutation. The scripted REAPER host harness additionally
  passes those fixtures through REAPER's documented full-path
  `TrackFX_SetPreset` API, requires the host-saved project state to expose the
  expected patch, and requires offline PCM byte-identical to exact `Rain
  Chain` restoration or exact/legacy `Flood Lock` restoration respectively.
  This is scripted host API ingestion evidence, not manual preset-browser UI
  validation;
- `IRemapParamID` same-class identity mappings for every stable parameter ID,
  with foreign class IDs and unknown parameter IDs rejected;
- immutable `IUnitInfo` factory program-list exposure and controller-thread
  program selection through prepared patch replacement. The program selector is
  stepped but not exposed as host-automatable; processor-queue program points
  remain compatibility-tolerant queue-only structural requests prepared by the
  bounded control worker because a structural patch swap cannot allocate or
  prepare inside the audio callback;
- no allocator calls in the guarded audio callback;
- extraction of the host-neutral runtime into `rizz-engine::forge_live`, with
  VST3 reduced to the format-specific ABI/parser/stream layer;
- portable recipe identity in newly saved session envelopes: exact immutable
  recipe names, nonzero semantic revisions and independent catalog version for
  both oscillators including implicit defaults; whole-field-absent state is
  explicitly legacy, while malformed/partial/unknown/mismatched identity is
  rejected before publication;
- bitwise plugin-versus-shared-runtime parity for the initial factory case,
  every canonical factory preset across deterministic key/velocity/sample-rate
  matrix cases, the five historical control tuples in fresh instances, all
  seven live matrix destinations across three representative routing presets
  plus wheel/pressure/bend under sample-offset automation, dense 17-point and
  irregular-block cutoff automation, host project position,
  continuous-then-loopback transport across three preset/key/velocity
  combinations and realtime/prefetch/offline processing modes, focused
  low/mid/high key and velocity combinations, sustain retrigger/release,
  all-notes-off normal release, all-sound-off panic, plus cutoff/bend
  audibility.

Not complete; these remain release blockers or later-milestone items:

- third-party DAW validation is currently limited to the scripted REAPER Linux
  smoke workflow below; broader manual validation in additional shipping DAWs
  and operating systems remains open;
- the full canonical parameter registry is not exposed yet;
- a professional editor and preset browser UI are not implemented;
- the complete multidimensional M3 parity matrix does not exist yet; the
  factory catalog, focused key/velocity combinations, dense and irregular-block
  cutoff motion, live-destination motion across three representative routing
  presets, voice actions and three loopback transport preset/key/velocity
  combinations are
  covered, but expression and broader multidimensional modulation/transport/
  key-range combinations remain incomplete;
- advanced host transport-loop edge cases, note expression, MPE and per-note
  controllers are not implemented;
- MIDI reset-all-controllers CC121 is not implemented. Exposing it requires an
  appended immutable host action parameter and owner-reviewed reset semantics:
  VST3 `IMidiMapping` resolves one controller to one parameter ID, while the
  lifecycle action must define exactly how wheel, pressure, bend and sustain
  return to their canonical default levels;
- structural patch controls are not continuous host automation yet; patch
  replacement uses prepared off-thread swaps, but structural control transitions
  still need a reviewed parameter contract;
- session state now records portable recipe identities and rejects mismatched
  current catalogs before publication, but no owner-approved migration exists
  for a future changed recipe revision. Such a revision requires an explicit
  semantic migration/classification decision before exact restoration can be
  claimed across it;
- the Windows x64 GNU cross-build compiles and is staged, but no Windows host
  has loaded or executed it; MSVC build, signing, performance measurement and
  target-machine performance measurement and final release approval are not
  done; macOS is not built. A local packaging assembler exists, but it only
  lays out/hash-stamps supplied binaries and does not constitute host
  validation; `docs/forge-plugin-release.md` is the draft release procedure;
- CLAP implementation has not started; the host-neutral extraction prerequisite
  is implemented in this branch, and `docs/forge-clap-adapter-plan.md` records
  the remaining format contract and implementation gates.

## Editor adapter boundary

The shared visual editor is owned separately. The VST3-side binding, host
gesture, embedding and harness contract is documented in
`docs/forge-editor-adapter-contract.md`. The first agreed control slice is
`osc1.pos` (`0x46470003`); reusable editor code must use canonical descriptors
and stable keys rather than host IDs or display order.

## Maintainer workflows

### How an upstream Forge change reaches the plugin

The plugin has no copied DSP or preset source. An approved upstream change to
`crates/rizz-dsp` or `crates/rizz-engine` reaches the plugin by merging or
rebasing this integration branch and rebuilding `plugins/forge-vst3`; its path
dependencies compile the integrated canonical source. If upstream changes
voice, transport, automation or patch semantics, run the plugin suite and the
shared-engine regression tests before review. A change in rendered output is
not automatically architectural drift: drift means the adapters diverge under
the same input contract, which the bitwise harness is designed to detect.

Shared-engine additions must remain narrow. Prefer adding host-independent
entry points to `ForgeNode` or shared DSP types over adding adapter-specific
duplicates. If workspace root files, `rizz-core` contracts, scripts or the root
lockfile need changes, stop and use the integrator change-request procedure.

### How to add a newly live parameter

1. Add or promote the canonical key in the shared Forge registry and runtime,
   with native tests proving it is audible.
2. Assign a new never-before-used host ID in `plugins/forge-vst3/src/lib.rs`.
   Do not reuse retired IDs and do not derive the host ID from the dense
   registry index.
3. Append the mapping to the table in this document; if replacing a control,
   keep a tombstone for the old ID and its compatibility behavior.
4. Derive name, unit, range, taper and normalization from the canonical
   descriptor. Do not hand-copy a divergent catalog.
5. Add regression coverage for uniqueness, normalization/plain conversion,
   sample-offset automation, state restore and native-versus-plugin audio.
6. Regenerate the parity report and review its supported/unsupported parameter
   delta.

Structural patch controls are not continuous host automation merely because
they exist in the registry. They need an explicit off-thread preparation and
safe swap design first; until then they belong in the report's explicit
unsupported list rather than a silent host control.

### How to add or change a factory preset

Add it only to the canonical `rizz-dsp` preset library and its canonical tests.
The plugin inherits the source and fingerprint automatically on rebuild. Never
add a plugin-only preset copy. Because session state stores expanded patch JSON
rather than a fragile preset reference, later renaming or removing a factory
preset must not change existing session restoration; cover that with a state
round-trip test when changing preset infrastructure.

### How to identify and resolve parity drift

Run the plugin suite and inspect `target/forge-parity-report.json`. First
classify the failure:

- adapter scheduling/conversion bug: fix the thin adapter only;
- shared runtime regression: fix or revert the shared change with the Forge
  owner and keep the native regression test;
- intentional canonical DSP improvement: both native and plugin outputs should
  change together, so bitwise adapter parity must still pass; update any
  evidence hashes only through the normal owner review;
- host-boundary representation difference: document the conversion and cover
  it with a focused test.

Unreviewed unsupported-parameter additions, fingerprint changes or audio
comparison failures are release-blocking until classified.

## Validation commands

From `plugins/forge-vst3`:

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
install -Dm755 target/debug/libforge_vst3.so \
  target/Forge.vst3/Contents/x86_64-linux/Forge.so

# Linux cross-compile check/staging for the Windows binary (not execution evidence):
cargo build --locked --target x86_64-pc-windows-gnu
install -Dm755 target/x86_64-pc-windows-gnu/debug/forge_vst3.dll \
  target/Forge.vst3/Contents/x86_64-win/Forge.vst3
```

From the repository root for shared-code regression coverage:

```sh
cargo test --locked -p rizz-engine forge_node::tests::live --lib
cargo clippy --locked -p rizz-engine -p rizz-dsp --all-targets -- -D warnings
```

The staged bundle was also scanned through RizzDAW's crash-isolated native
VST3 probe:

```sh
target/debug/rizzdaw-cli scan-plugins --one \
  "$PWD/plugins/forge-vst3/target/Forge.vst3" \
  --out /tmp/forge-scan.json
```

The probe exited 0 and reported `Forge` by `RizzDAW` as a VST3 instrument with
no audio inputs and one stereo output. The plugin unit suite additionally
stages the same bundle and renders a note through `rizz-plugin-clap`'s native
VST3 instrument host.

Independent pluginval and Steinberg VST3 SDK validator runs are integrated as
opt-in Linux tests because those validators are external binaries rather than
Cargo dependencies:

```sh
FORGE_PLUGINVAL=/path/to/pluginval   cargo test --locked external_pluginval_validation_when_configured -- --nocapture
FORGE_VST3_VALIDATOR=/path/to/validator   cargo test --locked external_steinberg_validator_when_configured -- --nocapture
FORGE_CARLA_DISCOVERY=/path/to/carla-discovery-native   cargo test --locked external_carla_discovery_when_configured -- --nocapture
FORGE_CARLA_SINGLE=/path/to/carla-single   cargo test --locked external_carla_single_smoke_when_configured -- --nocapture
FORGE_REAPER=/path/to/reaper   cargo test --locked external_reaper_daw_smoke_when_configured -- --nocapture
```

The REAPER harness is an optional third-party DAW workflow, not a build or
runtime dependency. `FORGE_REAPER` must point at a locally authorized REAPER
Linux installation or evaluation executable supplied by the operator; Forge
neither downloads nor distributes REAPER. The harness uses the public
command-line/ReaScript interface in `plugins/forge-vst3/scripts/reaper-smoke.sh`
and `reaper-build-project.lua`. It copies the staged `Forge.vst3` into an
isolated home directory, instantiates it as a VST3 instrument, builds one
project at the default state and one with all seven first-phase stable scalar
IDs changed (`filter1.cutoff` 0.9, `filter2.cutoff` 0.75, `osc1.pos` 0.62,
`osc2.pos` 0.58, `osc1.level` 0.77, `osc2.level` 0.66 and `glide.time` 0.44),
saves both projects, reopens them in fresh render processes and offline-renders
a C4 note at 48 kHz stereo, with independent projects rendering the same
note at 44.1, 88.2, 96 and 192 kHz to validate real host processing outside
the baseline rate. It also passes the checked-in standard
`rain-chain-linux.vstpreset` and `flood-lock-legacy-linux.vstpreset` files to
REAPER through the documented full-path `TrackFX_SetPreset` API before note
rendering; the host must report each load. For `Rain Chain`, the host-saved
project state must expose the `Rain Chain` scalar/program values and the
offline render must be PCM-identical to the exact `Rain Chain` session-state
render. For legacy `Flood Lock`, the checked-in container carries the legacy
component/controller state byte-exactly and its offline render must be
PCM-identical to both exact and legacy `Flood Lock` session-state renders.
Both must materially differ from default. This is scripted host API ingestion
evidence, not manual preset-browser UI validation. It also has REAPER set the host-visible
factory-program parameter directly to the normalized `Rain Chain` value,
saves and reopens that project, and compares its render with an otherwise
identical project whose VST3 state chunk is the canonical exact `Rain Chain`
portable-session fixture. A separate project attempts to create a
factory-program FX automation envelope; under the Option A contract REAPER does
not expose one for the nonautomatable parameter, and the harness requires the
resulting project to render PCM-identically to the unautomated default rather
than to `Rain Chain`. An archived real pre-upgrade REAPER project preserving
the old saved lane is kept read-only as a compatibility fixture. Under the
withdrawn flag this REAPER harness observes the lane as unavailable when the
project is reopened, dropped by a save-copy, and inert in offline render
(PCM-identical to the unautomated project). The same reopened project remains
audible in its stored default state, and direct manual selection of `Rain
Chain` recovers the exact `Rain Chain` render without resurrecting the lane.
The adapter nevertheless keeps stable-ID queue input as tolerant eventual
fallback for hosts that emit it. No deterministic sample-accurate or
offline-render program-automation timing is promised. A cutoff-named project
pair (the file and report names are retained for compatibility) drives all
seven first-phase stable scalar IDs directly and through simultaneous actual
REAPER FX automation envelopes at the same normalized positions
(`filter1.cutoff` 0.9, `filter2.cutoff` 0.75, `osc1.pos` 0.62,
`osc2.pos` 0.58, `osc1.level` 0.77, `osc2.level` 0.66 and `glide.time` 0.44),
requiring the automation render to be PCM-identical to direct host control,
repeatable across offline bounces, and materially different from the default
render. MIDI pitch-bend projects place maximum positive and minimum negative channel
pitch-bend messages before note onset; the harness requires each offline render
to be PCM-identical to an otherwise identical project whose host-visible Pitch
Bend parameter is set directly to normalized 1.0 or 0.0, and materially
different from the center/default render. Custom performance-state project pairs route mod wheel
to filter cutoff and channel pressure to oscillator position; maximum
mod-wheel CC1, channel-pressure messages and sustain CC64 before note onset must
render PCM-identically to the same patch state with the corresponding host
parameter indexes 7, 8 and 10 stored as normalized 1.0, both simultaneously
and in separately isolated per-controller pairs, while materially differing
from the center/default render. MIDI lifecycle projects place all-notes-off
CC123 or all-sound-off CC120 during the sounding note. All-notes-off must
render PCM-identically to a reference project whose note ends at the same
project time, while all-sound-off must match the full-note render before the
trigger and become silent after it. It also opens the floating editor
in the real host at portable `ui_scale` 1.0 and 1.25 and uses X11 window-tree
geometry to require the plugin's native child surface to scale exactly from
1280x720 to 1600x900; this is real non-unit host scale-negotiation evidence,
not only the in-process fallback tests. The A1.1 osc1.pos probe starts MIDI
playback in REAPER's isolated dummy-audio configuration, closes and reopens
the editor during playback, drags the visible native rotary control to 0.62
with scripted XTEST pointer events, requires host-observed continuous movement,
requires host writes 0.62→0.40→0.62 to be visually reflected, saves and
reopens the project, requires saved/reopened offline renders to be
PCM-byte-identical, and requires the 0.62 render to differ materially from the
same MIDI history at the default position. It additionally writes projects whose
VST3 state chunks contain the shared exact and legacy `Flood Lock`
portable-session fixtures, reopens those projects in fresh render processes,
and renders them. Additional negative projects replace the duplicated state
payload with malformed JSON, a future envelope version, duplicate-key JSON or a
recipe-revision mismatch. Each negative project must render PCM-identically to
the fresh default state and materially different from the exact fixture,
showing that rejection does not partially mutate the active generation.
It then verifies that all renders are non-silent, that repeated
altered-project and scalar-automation renders are PCM-identical, that the
default and altered renders materially differ, that direct host-driven
`Rain Chain` recall is PCM-identical to the canonical exact fixture render and
materially differs from default, that no new factory-program automation lane is
exposed, that the archived pre-upgrade legacy lane is unavailable on reopen,
dropped by save-copy, inert and PCM-identical to the unautomated offline
render, that direct manual recovery selects `Rain Chain` exactly without
resurrecting the lane, that actual positive and negative MIDI pitch-bend input is PCM-identical to
direct host Pitch Bend control and materially different from center/default,
that simultaneous and separately isolated maximum MIDI mod-wheel,
channel-pressure and sustain input is PCM-identical to the corresponding direct
host performance state and materially different from center/default, that MIDI
all-notes-off is PCM-identical to an early note-off reference while
all-sound-off matches the pre-trigger full-note render and becomes silent after
the trigger, that the real-host editor child surface scales exactly with
non-unit host scale, that
exact and legacy fixture restoration are
PCM-identical to each other while materially differing from the default render,
that malformed, future-version, duplicate-key and recipe-mismatched state are
rejected without partial restoration, and that the serialized project state
recalls all seven scalar positions plus
the selected program within host float precision and portable
`Basic`/revision-1 recipe identities where those identities are present. This
exercises actual third-party DAW instantiation, direct host program selection,
Option A automation-withdrawal compatibility, MIDI pitch-bend,
wheel/pressure/sustain and all-notes-off/all-sound-off host mapping,
exact/legacy session-state restoration, scripted `.vstpreset` API ingestion for exact `Rain Chain` and legacy `Flood Lock`,
invalid-state rejection, non-48 kHz host rendering and offline audio rendering
rather than merely plugin scanning.

With pluginval 1.0.4 this validated the current staged `Forge.vst3` bundle at
strictness level 5 including its editor/open-editor/editor-automation tests and
completed with `SUCCESS`. The official Steinberg validator exercises the same
staged bundle and must report zero failed tests. Carla discovery must classify
Forge as a synth with no audio
inputs, stereo output, one MIDI input and 14 parameters; the Carla
single-plugin smoke must instantiate it under the dummy engine and complete the
initial plugin action without a fatal engine failure. The machine-readable
parity report executes each configured validator/host probe and records the
observed exit status, markers, bundle path and binary fingerprint. Without that
configuration entries are explicitly `filtered/not_run`. Compiled harness
entries are marked as compiled coverage rather than independent host evidence.
When `FORGE_CARLA_EDITOR_INPUT=1` is also set, the Linux test harness opens
the visible Carla single-plugin VST3 host on a private Xvfb display. Because a
bare Xvfb server has no window-manager-created atoms, the harness keeps a live
atom-priming client for the standard window-manager atoms Carla/JUCE queries;
this emulates only display-server baseline state and does not synthesize host
plug-in callbacks. `scripts/carla-editor-input.py` then sends synthetic X11
XTEST wheel, keyboard and Shift-fine drag events to the real plugin editor
window and uses Carla's own SIGUSR1 `.carxs` state save plus cropped window
captures to verify host-observed state and visible readout changes. The
required positive evidence is canonical `osc1.pos` movement to exactly 0.62,
with every non-target parameter unchanged and matching component/controller
state. The harness also writes the exact decoded `IComponent` bytes
Carla/JUCE saved after the input sequence, restores them through a fresh
compiled VST3 instance and requires a byte-exact resave; this is host-container
state-portability evidence, not cross-platform or legacy-version migration
evidence. Keyboard delivery remains host-dependent and is recorded explicitly
rather than treated as guaranteed coverage. Carla input coverage is real
host/editor evidence, but it is still scripted XTEST input rather than manual
interaction, complete host session validation or audible render validation.
Carla smoke coverage is not full DAW session validation or audible render
validation. The REAPER smoke is full session/render evidence for that one host
on Linux, but it is not a substitute for manual validation in additional
shipping DAWs, Windows/macOS hosts, or long interactive editing sessions.

The official validator may additionally log rejected positive probe rates
outside 44.1-192 kHz or fractional rates. Those rejections are intentional at
this contract stage: canonical `ForgeNode` accepts only integer 44.1-192 kHz
sample rates, and broadening them is a shared-engine contract decision rather
than VST3-local host compatibility work. They are informational validator
messages when zero tests fail, not evidence of a passing extended-rate
implementation.
