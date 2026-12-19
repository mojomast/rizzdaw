# Forge CLAP adapter feasibility and implementation plan

Status: M6 implementation planning current. The M6.1 host-neutral runtime
extraction is implemented as `rizz-engine::forge_live`; the post-extraction
VST3 parity/automation suite passed at `642375e7`, and the current VST3 head
has since added portable session/host validation, native editor shell
lifecycle coverage and host-driven factory-program recall. CLAP implementation
has not started. This document is a work breakdown and contract-decision list,
not compatibility evidence.

Current external constraint: VST3 factory-program automation exposure is
withdrawn under the owner's interim Option A contract because structural
replacement is prepared asynchronously and applied at audio-block boundaries.
CLAP must not expose an automatable structural preset replacement control under
this contract. Direct/manual preset load or selection through a nonautomatable
control or preset-discovery load does not have the same offline-render timing
requirement as host automation; deterministic advance preparation remains
separate future Option B design work.

## Feasibility decision

A CLAP adapter is feasible without weakening the single-Forge rule. The same
canonical `rizz-dsp`/`rizz-engine` runtime used by the native instrument and
VST3 can be hosted in a thin `clack-plugin` adapter. `clack-plugin` and
`clack-extensions` are already approved and pinned at `=0.2.0` for RizzDAW's
CLAP test plugin, are MIT OR Apache-2.0, and require no proprietary SDK.

CLAP is not a replacement for VST3 distribution: host coverage differs, and
RizzDAW's own host support must be validated independently. The correct product
shape is two thin format adapters over one runtime.

## Required architecture

Do not copy the VST3 adapter into a CLAP crate. The VST3 extraction now
provides host-neutral machinery that CLAP also needs:

- canonical patch binding/expansion and self-contained session-state encoding;
- prepared render/parameter generations;
- wait-free block-boundary publication and retirement off the audio callback;
- note-ID/lane routing and momentary performance actions;
- host transport anchoring and deterministic live automation control input;
- parameter identity, conversion, formatting and immutable factory-preset data.

Before the CLAP audio adapter is implemented, the host-neutral adapter runtime
must live in shared ownership. That extraction now exists as
`rizz-engine::forge_live`; it reuses canonical `ForgeNode` and does not alter
DSP or voice rendering. VST3 consumes the extraction first. CLAP is added only
after the post-extraction VST3 bitwise parity suite remains green. This is the
main architectural gate for M6. `docs/changes/CR-draft-forge-live-runtime.md`
records the approved contract.

## Proposed crate and dependencies

Create an isolated `plugins/forge-clap` workspace, mirroring the VST3 layout:

- path dependencies on canonical `rizz-core`, `rizz-dsp` and `rizz-engine`;
- `clack-plugin = "=0.2.0"`;
- `clack-extensions = "=0.2.0"` with plugin-side `audio-ports`, `note-ports`,
  `params`, `state`, `latency`, `tail`, and later preset-discovery/GUI features
  only when used;
- no dependency added to the native DAW unless the host itself needs it;
- MIT OR Apache-2.0 crate metadata and generated third-party notices in release
  artifacts.

Use plugin ID `org.rizzdaw.forge` unless the owner chooses a different final
reverse-DNS identity. The CLAP descriptor is an instrument with stereo main
output, one CLAP-note input port, zero latency, and dynamic tail.

## Format mapping contract

`docs/forge-parameter-id-mapping.md` is the proposed canonical-key/VST3/CLAP
parameter identity and interpolation boundary. It must be frozen before CLAP
adapter implementation.

Exact pinned-`clack` 0.2.0 constraints verified from the dependency source:

- `ParamValueEvent` carries only time, parameter ID, a PCKN target, a cookie
  and one `f64` plain parameter value. There is no curve type, slope or
  normalized-host-value convention. Treating sparse events as if they were
  VST3 linear normalized automation segments would invent behavior, so CLAP
  parity tests must compare the effective stepped control curve after
  plain-to-canonical conversion rather than raw VST3 queue bytes.
  `ParamModEvent` is a separate modulation event, not an automation value,
  and must not be silently treated as the same input.
- CLAP parameter flags distinguish automation from modulation and global from
  per-port, per-channel, per-key and per-note-ID targets. They also include
  stepped/enum/read-only/hidden/periodic and `REQUIRES_PROCESS` metadata.
  `REQUIRES_PROCESS` means a change affects output and must be delivered
  through `process` while active. Numeric ID reuse therefore does not imply
  reuse of VST3 flags, normalized ranges or interpolation semantics.
- CLAP note ports independently negotiate CLAP note events, MIDI1, MIDI/MPE
  and MIDI2 dialects. Supporting CLAP note events alone does not define how a
  host-sent MIDI stream, channel pressure, pitch bend or sustain controller is
  interpreted. Core event flags also distinguish live events from playback and
  provide `DONT_RECORD`; internal MIDI-to-parameter mapping must not cause the
  host to double-record MIDI and parameter automation.
- `NoteExpressionEvent` supports pressure and other expressions targeted by
  PCKN and is explicitly per-voice. Forge's current wheel/pressure/bend
  controls are instrument-global host parameters; per-note expressions must
  not be collapsed into them silently.
- `TransportEvent` exposes flags, beat and second positions, tempo and
  `tempo_inc`. The shared Forge live transport currently accepts a constant
  tempo plus sample/musical anchors. Block-start beats are well-defined;
  continuous in-block tempo ramps need an explicit adapter/runtime contract.
- CLAP state is a byte stream. The shared Forge session JSON is already
  self-contained and versioned, so no additional adapter-specific magic or
  framing is required unless an owner wants binary envelope versioning. The
  optional state-context extension distinguishes preset, duplicate and project
  operations even when the payload format is the same.
- `clack-extensions` 0.2.0 includes preset-discovery factory/provider types
  and a preset-load extension. Providers can enumerate built-in presets from
  `Location::Plugin` with an opaque stable load key; host-discovered preset
  files are a separate location kind and are not implied by factory-preset
  support. The authorized local REAPER installation also
  advertises CLAP factory-preset loading support, making preset discovery a
  concrete host-compatible path rather than a theoretical extension.

| Shared/VST3 concept | CLAP mapping | Gate |
|---|---|---|
| stereo output bus | one main stereo output port | host probes port count/type/flags |
| live MIDI notes | preferred CLAP note events plus the owner-approved MIDI dialect set on one input note port | overlapping note IDs and release tails bit-match shared runtime |
| VST3 note IDs | CLAP note IDs where supplied, including wildcard/unknown-ID behavior defined explicitly; otherwise adapter lane assignment with no fallback collisions | overlapping same-key notes remain independent and wildcard/unknown IDs are traced separately |
| normalized VST3 parameter queues | plain CLAP values converted at the adapter boundary; input events are discrete sample-offset values and do not imply VST3 interpolation | dense, block-edge, same-offset, endpoint-conversion and irregular-block traces before implementation |
| wheel/pressure/bend controls | plain global parameters in the recommended v1 contract; no silent per-note expression collapse | targeted-expression drop/rejection behavior traced before implementation |
| sustain/all-notes-off/panic | host input semantics remain adapter controls; CLAP `NOTE_END` is plugin-to-host voice retirement notification, not host sustain; use choke semantics only for hard retirement | choke, sustain-release and all-notes-off versus panic tests separately |
| `projectTimeSamples` | `transport.song_pos_seconds` converted at the actual sample rate | sample-exact anchor tests |
| `projectTimeMusic` | `transport.song_pos_beats` using CLAP timeline semantics | tempo-change, loopback and half-tick parity against the shared anchor contract |
| factory program list | recommended preset discovery plus stepped nonautomatable compatibility parameter; no automatable structural program control while the VST3 decision is unresolved | exact factory recall/stale-sequence behavior in an authorized host |
| component state | CLAP state extension with the same self-contained patch JSON and schema/version identity as the shared state contract | invalid/truncated/future-state rejection and exact restore |
| editor | shared Forge editor through CLAP GUI after the shared visual editor exists | no duplicate plugin-specific editor |

Stable numeric parameter IDs can intentionally match the VST3 host IDs because
both formats expose `u32` IDs. That does not make semantics identical: each
adapter still documents which parameters are automatable, read-only, stepped,
momentary or structural.

## Remaining contract decisions before format-specific code

These decisions are intentionally separate from the already approved runtime
extraction. They must be answered in the adapter contract before public CLAP
behavior is frozen:

1. **Parameter IDs:** recommended default is to reuse the VST3 numeric IDs in
   `docs/forge-parameter-id-mapping.md` because both formats expose `u32` IDs
   and the canonical keys are already stable. Flags remain format-specific:
   continuous scalar/performance controls are global automatable parameters,
   momentary controls retain their existing semantics, and preset selection is
   not automatable unless the owner separately accepts a deterministic
   structural-automation design.
2. **Parameter event interpolation:** recommended default is step-at-sample.
   CLAP value events are statements of value, not ramp segments. Each event
   becomes an effective control step at its sample offset inside the shared
   bounded control-input representation; if two events share an offset, input
   order is preserved and the last effective value wins exactly as the shared
   ordering rules define. Golden tests compare rendered audio against shared
   runtime traces driven by that effective stepped curve, not against raw VST3
   linear-segment input.
3. **Wheel/pressure/bend representation:** recommended default is plain global
   parameters only. Do not implement CLAP per-note expressions in v1. Wildcard
   or global expression input may be translated only if the final contract
   proves it is semantically global; key/channel/note-ID-targeted expressions are
   outside current canonical Forge semantics and must be dropped or rejected
   deterministically, never folded into the global control.
4. **Factory presets:** recommended default is preset discovery plus a stepped
   nonautomatable compatibility parameter. Preset discovery is the primary
   CLAP-native interface; the parameter exists for hosts that expose preset
   selection as a control. Either path uses the same structural prepared
   replacement and exact host-backed parameter reset as VST3 direct program
   selection. No automatable preset parameter is exposed while the VST3
   offline-render design question is unresolved.
5. **State identity:** recommended default is no additional adapter magic or
   framing. Write the exact shared Forge session JSON bytes to the CLAP state
   stream and read them through the same decoder. Malformed, duplicate-key,
   catalog-mismatched and partial recipe identities must reject without
   generation mutation just as VST3 does.
6. **Lifecycle ownership:** activate/deactivate/start/stop/reset and flush must
   map onto the shared prepared-generation/live-reset machinery without
   allocation or blocking in `process`. Control-thread preset loads may use the
   same sequencing worker model as VST3, but format callbacks must not grow
   shared ownership into a second runtime.
7. **Tail and `NOTE_END`:** define dynamic tail reporting and bounded output
   event capacity for voice-retirement notifications. `NOTE_END` is output
   notification only, never sustain input. Output-capacity exhaustion is a
   deterministic drop counter, not allocation or retry inside `process`.
8. **Transport:** recommended default is to use `song_pos_beats` when
   `HAS_BEATS_TIMELINE` is present, otherwise fall back to deriving position
   from `song_pos_seconds` and tempo only where that conversion is exact under
   the shared 960-PPQ contract. Use block-start tempo for v1. `tempo_inc` and
   in-block transport events need explicit characterization before they are
   honored; ignoring them silently would be a format-contract bug.
9. **Host validation targets:** RizzDAW's own `rizz-plugin-clap` host harness
   is the first executable gate. The authorized local REAPER installation is
   the leading independent Linux target because it supports CLAP factory
   presets; Windows validation needs the QA host to identify an authorized
   independent CLAP host/version before implementation rather than after.
10. **GUI embedding:** defer until the shared editor contract acknowledges the
    plugin-owned host mapping; no CLAP-specific visual editor or duplicated
    control implementation.
11. **Parameter modulation:** recommended default is no `IS_MODULATABLE*`
    flags in v1. Automation and modulation are distinct CLAP inputs, and the
    shared Forge runtime currently has deterministic host automation/control
    values but no canonical modulation-sum contract. Unexpected targeted or
    global `ParamModEvent` input must be ignored with a deterministic drop
    counter if it arrives despite the flags; it must not be added to or
    overwrite automation silently.
12. **Parameter flag freeze:** the implementation table must state exact
    `IS_AUTOMATABLE`, `IS_STEPPED`, `IS_ENUM`, `IS_READONLY`, `IS_HIDDEN`,
    `IS_PERIODIC` and `REQUIRES_PROCESS` bits per canonical key before coding.
    Recommended default: continuous scalar/performance controls are global
    automatable, non-stepped and require process; preset selection is
    stepped/enum, nonautomatable and requires process. No
    per-channel/key/note/port automation or modulation bits are set in v1.
    Pinned `clack` 0.2.0 exposes no direct equivalent of the VST3
    momentary flag. Recommended default: omit lifecycle controls from the
    v1 parameter surface and reserve their stable IDs because their MIDI1
    forms arrive through the note-input dialect. If the owner requires a
    parameter compatibility surface, expose stepped trigger parameters
    without momentary metadata and use the frozen independent-of-payload
    trigger contract.
13. **Note dialect negotiation:** recommended default is preferred CLAP note
    events plus MIDI1 compatibility on the same input port; MIDI/MPE and MIDI2
    are not advertised in v1. MIDI1 note-on/off, channel pressure, pitch bend,
    mod wheel, sustain, all-notes-off and all-sound-off must map through the
    same shared semantics validated for VST3 rather than a parallel synthesizer
    behavior. SysEx, MIDI2 and MPE input are outside the v1 contract. If the
    owner instead chooses CLAP events only, the compatibility cost and host
    fallback behavior must be recorded explicitly.
14. **Event targeting/cookies:** parameter events targeted to a non-global
    port/channel/key/note ID are outside the global v1 parameter contract and
    need deterministic rejection/drop accounting. Cookies may be used only as
    host-supplied opaque validation metadata; stable parameter IDs remain the
    canonical identity and cookie mismatch must not clone or fork parameter
    semantics.
15. **Preset-discovery identity:** recommended default is a single provider
    exposing only the immutable factory programs from `Location::Plugin` in
    v1, with no user-preset file discovery. The load key must be immutable
    host-browser data; use the zero-padded decimal factory index `000`..`127`
    unless the owner chooses a canonical-key string. The provider ID needs the
    same owner review as the plugin reverse-DNS identity. Unknown locations,
    unknown keys, duplicate current selection and stale preparation must fail
    or no-op deterministically without replacing newer state.
16. **State context:** recommended default is to implement state-context with
    identical self-contained JSON semantics for preset, duplicate and project
    operations because Forge state has no external-resource references.
    Alternatively the owner may omit the optional extension in v1; either way
    generic state load/save and every implemented context need the same exact
    positive and negative restoration matrix as VST3.
17. **Plain-value conversion:** recommended default is canonical plain units
    rather than VST3 normalized positions: cutoff in Hz, oscillator positions
    and levels as ratios, glide in seconds, wheel/pressure as 0..1, bend as
    bipolar -1..1, sustain/actions as stepped 0/1 values and factory programs
    as integer indices 0..127. The adapter converts those plain values into the
    shared runtime's canonical normalized positions at the host boundary. A
    host-generated dense linear curve in plain CLAP units therefore must not be
    claimed bit-identical to a VST3 normalized linear queue; parity compares
    the effective converted stepped curve. If the owner instead chooses
    normalized positions for bitwise host-trace similarity, the host usability
    and unit-display cost must be recorded explicitly.
18. **MIDI feedback/recording:** if MIDI1 input is internally mapped to
    exposed performance parameters, recommended default is corresponding output
    `ParamValueEvent` notifications for wheel, pressure, bend and sustain with
    `DONT_RECORD` set and input liveness preserved through `IS_LIVE`; lifecycle
    triggers do not emit persistent value feedback. This keeps host control
    surfaces synchronized without double-recording MIDI and parameter
    automation. The owner may instead choose voice-only internal MIDI handling,
    but then the host/GUI synchronization cost must be explicit.

## Executable work breakdown

- **W0 contract freeze (documentation/review only).** Resolve the decisions
  above, update the parameter-ID table from proposed to frozen, and record any
  owner-required deviations. The freeze must explicitly include step-at-sample
  parameter semantics or an owner-approved alternative, global-only performance
  controls or an approved per-note DSP contract change, preset-discovery
  behavior, transport-ramp behavior and the unresolved VST3 structural-program
  automation decision. No crate or DSP scaffold is created here.
- **W1 crate shell.** Create isolated `plugins/forge-clap` with path deps on
  canonical crates, `clack-plugin = "=0.2.0"`, plugin ID, descriptor metadata,
  stereo audio output and one note input. Acceptance: actual scan/instantiation
  through RizzDAW's existing `rizz-plugin-clap` host harness, not compilation.
- **W2 lifecycle/state.** Implement activation, processing state, reset, sample
  rate/block setup, exact state save/load and rejection using
  `rizz-engine::forge_live` without copying logic. Acceptance: portable fixture
  corpus round-trips byte-exactly and negative fixtures leave generation/state
  intact.
- **W3 audio/note path.** Convert negotiated CLAP note and approved MIDI1 input
  events into the shared adapter event representation with
  positive/unknown/wildcard note-ID semantics characterized by golden tests.
  Acceptance: bitwise parity against `ForgeNode` for overlapping same-key
  lanes, release tails, sustain and panic.
- **W4 parameter path.** Implement the frozen ID table, descriptor conversion,
  host gestures and frozen effective control-curve representation. Acceptance:
  dense, endpoint, same-offset, irregular-block, bufferless-flush, plain-unit
  conversion and generation-interleaving parity tests pass against shared
  runtime traces driven by the same effective curve.
- **W5 transport/performance.** Implement transport conversion and global
  performance controls according to W0. Acceptance: loopback/seek/tempo-change
  and wheel/pressure/bend bitwise traces match the shared runtime; unsupported
  per-note expressions and in-block tempo ramps have explicit deterministic
  behavior plus tests. MIDI feedback events carry the frozen
  `DONT_RECORD`/`IS_LIVE` behavior without double-recording.
- **W6 preset discovery/selection.** Implement the frozen preset-discovery
  provider/load path, stable load keys and any nonautomatable stepped
  compatibility parameter.
  Acceptance: REAPER or another authorized independent host can enumerate and
  load factory presets, duplicate current selection is a no-op, stale or
  invalid load cannot overwrite newer structural state, and exact recall is
  byte-identical to the canonical fixture render.
- **W7 tail/output events.** Implement dynamic tail reporting and bounded
  `NOTE_END` output without audio-thread allocation. Acceptance: retirement
  ordering and capacity-drop behavior are deterministic and documented.
- **W8 host validation/package.** Run RizzDAW host plus authorized independent
  hosts on Linux/Windows, then package `.clap` with hashes/notices. Acceptance:
  actual executable host logs and artifact hashes; compilation or scanning is
  never called compatibility evidence.

## Implementation slices

1. **M6.0 — contract freeze.** Record final plugin ID, feature flags, canonical
   key/VST3/CLAP parameter ID table, effective parameter-event curve,
   global-only versus per-note performance-input boundary, transport
   interpretation, state byte-stream identity and preset-discovery behavior.
   Include the shared-runtime extraction CR. Plugin-owned golden VST3 adapter
   traces and retirement counters now exist in the harness for lane
   allocation/reuse/choke, generation publication/retirement, same-offset
   ordering, parameter queue interpolation, sustain-release, wildcard/unknown
   note IDs, block-scoped transport flags and seek/loopback positions. These
   traces characterized the completed extraction and become the regression
   baseline for CLAP. This characterization creates no new crate, no parallel
   DSP implementation and no RC3 dependency.
2. **M6.1 — extraction.** Move host-neutral prepared-generation/state/parameter
   machinery out of the VST3 crate without behavior changes, reusing
   `ForgeNode` and the original 960 PPQ musical tick contract. Gate: existing
   VST3 pluginval/bitwise suite and golden traces remain green. **Implemented**
   as `rizz-engine::forge_live`; remaining work starts at W0/W1 above rather
   than repeating extraction.
3. **M6.2 — loadable shell.** Build `Forge.clap`, export entry/factory, expose
   audio/note/params/state extensions, and scan/instantiate through an actual
   CLAP host harness. Compilation alone is not evidence.
4. **M6.3 — genuine audio.** Render live CLAP notes through the canonical
   runtime and compare bitwise with the same shared references and block-size
   matrix used for VST3.
5. **M6.4 — automation/transport/state.** Implement the frozen parameter-event
   curve at sample offsets, global performance controls, transport anchoring,
   state round-trip, patch replacement and generation-concurrency
   interleavings.
6. **M6.5 — host validation.** Validate in RizzDAW's CLAP host and at least one
   independent host or validator on Windows and Linux. REAPER is the leading
   authorized Linux candidate because the installed copy advertises CLAP and
   factory-preset support. Record actual binary hashes, command lines, host
   versions and failures separately from compiled coverage.
7. **M6.6 — packaging.** Extend package assembly for single-file `.clap`
   artifacts and platform install documentation; include dependency notices and
   never mark unsigned/macOS artifacts as release-ready.

## Non-goals and risks

- No second synth, voice allocator, preset representation, parameter registry,
  rendering engine or pre-extraction crate scaffold.
- No CLAP GUI before the shared professional Forge editor exists.
- No claim of host compatibility from scanning, compilation or unit-only calls.
- CLAP note-expression semantics and preset discovery are the largest format
  mismatches; both need explicit owner/interface decisions before public API
  freeze.
- `clack` 0.2.0 API coverage must be verified against the exact pinned crate;
  do not design from upstream documentation alone.

## Minimum acceptance evidence

M6 is complete only when all are true:

- the shared-runtime extraction landed without VST3 parity regression;
- the actual compiled `.clap` renders canonical Forge audio from live CLAP note
  events in a host harness;
- bitwise native/VST3/CLAP parity covers the same representative factory,
  key/velocity, dense automation, transport, block-size and state matrix;
- audio-thread allocation guards and generation-concurrency tests pass;
- independent host evidence is recorded for Windows and Linux;
- release packaging contains validated binaries, hashes, licenses and generated
  dependency notices.
