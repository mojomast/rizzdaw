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

Patch-owned `macro1` through `macro8` matrix sources and factory
`inputs.mappings` performance shortcuts do not add host parameter IDs. Macro
edits are local canonical patch transactions. Factory shortcuts are interpreted
through the shared performance contract: when the mapping spans the full
normalized range of a destination that already has a stable host ID (currently
`osc1.pos` for `Vowel/Table`), the adapter reuses that existing host-backed
automation path; non-host-backed or narrowed destinations commit as complete
local patch replacements with only the standard dirty/refresh restart. This preserves the append-only host contract while keeping macro
sources distinct from preset-authored shortcuts.

## Real-time contract

The audio callback is bounded and allocation-free. It must not perform heap
allocation/deallocation, blocking locks, filesystem access, network access,
logging, panics or unbounded work.

Current implementation rules:

- event and automation queues have fixed maximum counts and preallocated
  backing vectors;
- host event overflow increments a bounded drop counter rather than allocating.
  Lists of at most 256 events keep their exact existing prefix behavior. For an
  oversize list, the adapter reads only the first 255 events and reserves the
  final adapter slot for a panic at the last frame of the block, because an
  unread suffix could contain releases for currently held keys. This overflow
  policy is deliberately conservative rather than lossless: it can retire held
  or newly accepted notes even when the unread suffix was irrelevant, but it is
  pedal-independent, bounded, allocation-free and never leaves a stuck voice;
  the following block can allocate new notes normally. Hosts requiring musical
  continuity must chunk input so no block exceeds the fixed event capacity.
  The two-instance fixture keeps oversize input on one instance, proves the
  peer remains bit-identical to the shared-runtime reference without reset,
  and verifies ordinary finite audio after suspend/resume. A combined
  regression additionally adopts a prepared generation at the same block
  boundary as oversize input and explicit panic automation, observes both
  panic triggers at the final frame without callback allocation, verifies
  replacement adoption plus next-attack recovery, and leaves a simultaneous
  peer bit-identical to the shared runtime;
- dropped-event diagnostics are cumulative instance telemetry, not render or
  patch state. The audio lane records only atomic increments for unread
  host-input overflow, bounded adapter-queue overflow and live-conversion
  overflow; the editor polls that lock-free revision outside the audio
  callback and paints the per-category plus total counters on the Output
  page. The counters survive generation replacement and the fixed queue
  capacities remain 256 adapter events, 387 control events, 673 live events
  and 128 automation points per lane;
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
  does not clone or drop its allocation. A superseded still-unconsumed prepared
  generation is dropped on the publishing control thread because it never
  entered audio. Adapter publication paths reclaim the bounded retirement ring
  before preparing/publishing again. A conforming dense replacement schedule
  can fill at most both bounded slots when one already-published generation is
  adopted while the next serialized control preparation is in flight and its
  publication is adopted before another control operation; the following
  control operation reclaims both before preparing again. If a nonconforming
  caller bypassed that serialized control contract and
  filled both retirement slots, the exchange intentionally leaks that outgoing
  shell rather than deallocating heavyweight DSP state inside the audio
  callback;
- live rendering does not sort or scan the compiled-score prefix on transport
  jumps;
- no file, network or logging calls exist in the processor path.

The allocator-guard test covers the audio callback with simultaneous note,
scalar automation and queue-only program input, including application of a
prepared handoff. A dense replacement regression drives twelve successive
adoption blocks with factory generations, supersedes one still-unconsumed
preparation, and proves that every per-block adoption performs zero allocator
calls, queues exactly one outgoing generation, and leaves that retirement to
the next control-thread publication/teardown. A second interleaving regression
fills both retirement slots across consecutive adoptions without an
audio-thread drop, then proves the next serialized control publication reclaims
both before preparing. The machine-readable parity report additionally records
`callback_allocation_measurements` for note traffic with scalar automation,
factory-program compatibility queue input, sustain/panic action parameters,
zero-frame parameter flushes and a 4096-frame render. Each row counts
same-thread allocator calls inside one actual VST3 `process` callback after
setup/input construction and before teardown; the expected count is zero. A
teardown test verifies the retired state remains queued during the callback and
is reclaimed by control-thread termination. A zero-frame dense-bend regression
flushes 160 same-sample bend points plus a factory program point through one
bufferless callback. The harness proves that only the bounded first 128 bend
points are scanned, the intentional point-127 value 0.75 reaches the outgoing
generation bit-exactly, overflow suffix points cannot win, a following
one-point-per-frame 0.75→0.875 bend ramp matches the shared control hook
bit-exactly in the outgoing generation, program preparation is deferred to the
gated control worker, the next nonzero block adopts exactly one Rain Chain
generation, dense bend writeback does not carry into that factory replacement,
and zero-frame flushing plus both pre/post-swap render callbacks perform zero
allocator calls. A dense irregular burst regression
additionally drives contiguous 17/127/512-frame blocks with 17, 127 and 128
cutoff points respectively. The concatenated plugin output is bit-identical to
the shared `ForgeNode` control-hook reference across those block boundaries,
the final point at sample 655 becomes the persistent host parameter value, and
all three actual `process` callbacks together perform zero allocator calls.
The machine-readable parity report records the point counts, final host value,
comparison result and allocator count. A native silent-idle regression then
stages the actual Linux host, processes eight contiguous silent 128-frame
blocks, and wakes Forge with a fresh attack. The combined output is
bit-identical to a continuously processing shared Forge reference, the silent
prefix is exact digital silence, and the attack remains audible at the correct
block boundary. The attack differs from an otherwise identical immediate attack
in this factory case, proving that silent-input processing advances the time
state heard by the wake rather than freezing or skipping it. The embedded ABI
reports the canonical twenty-second maximum
tail at 48 kHz; audible active output is never marked silent, while stopped
processing marks both stereo channels silent. Runnable exact-zero output is
currently reported with the conservative non-silent hint, and the parity report
records that flag together with best wall-clock silent/held/release batch costs
as diagnostic evidence. This is necessary evidence but not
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

### Matched host-to-live schedule evidence

The executable `matched_live_schedule_ids_pressure_sustain_and_peer_fingerprints`
fixture is the canonical host→`forge_live` identity example for Studio and
Linux consumers. At 48 kHz it sends channel-pressure points `(4, 0.25)`,
`(80, 0.9)` and `(180, 0.5)` through host ID `0x46470102`, sustain points
`(0, 1.0)` and `(32, 0.0)` through host ID `0x46470104`, and the following
exact note schedule at pitch 60. Positive host note IDs are exact within the
same channel+pitch key; the VST3 plug-in user range `-10000..=-1000` is exact
in the same way, while `-1` and other negative non-user values keep the
historical same-key wildcard fallback.

| Host input | Matched `forge_live` result |
| --- | --- |
| sample 1 channel 0 note-on ID 11 velocity 1.0 | lane 0 note-on |
| sample 3 channel 0 note-on ID 12 velocity 0.7 | lane 1 note-on |
| sample 5 channel 0 note-off ID 11 | deferred by sustain, no immediate gate |
| sample 7 channel 1 note-on ID 21 velocity 0.8 | lane 2 note-on |
| sample 9 channel 1 note-off ID 21 | deferred by sustain, no immediate gate |
| sample 12 channel 0 note-on ID 11 velocity 0.55 | lane 3 note-on; sustained lane 0 is not cut |
| sample 14 channel 0 note-off unknown ID 99 | no gate |
| sample 16 channel 0 note-off ID 12 | deferred by sustain, no immediate gate |
| sample 20 channel 0 note-on ID 11 velocity 0.65 | lane 3 note-off then note-on at the same sample |
| sample 24 channel 0 note-off ID 11 | deferred by sustain, no immediate gate |
| sample 32 sustain off | lane 0/1/2/3 note-offs in lane order |
| sample 34 channel 0 note-on ID 13 velocity 0.9 | lane 0 note-on |
| sample 240 channel 0 note-off ID 13 | lane 0 note-off |

The fixture compares actual VST3 output bit-for-bit with canonical `ForgeNode`
live rendering driven by those lane gates and writes exact machine-readable
schedules plus current stereo FNV-1a64 fingerprints to
`plugins/forge-vst3/target/forge-live-schedule-report.json` in release tests
(or `forge-live-schedule-report-debug.json` in debug tests). It also records
windowed final-note release hashes for samples 240..320 and 320..512. Its
overflow row uses 300 input events against capacity 256, records the
conservative first-255-plus-end-of-block-panic output hash, and proves the
simultaneous peer instance remains bit-identical to the shared runtime.
Fingerprints are current evidence inputs for Studio/Linux comparison, not
immutable DSP invariants; they must be regenerated whenever canonical Forge
sound or the adapter boundary legitimately changes.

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
- bit-exact host-to-shared-runtime comparison for identical pitch and explicit
  note ID overlap across channels through sustain, oldest-lane steals and
  untagged releases;
- mixed-owner same-pitch release parity: editor audition user-range identity
  `-1000` overlaps positive host identities 7/8 at pitch 60 on channel 15.
  Simultaneous exact audition and first-host releases retire only their own
  lanes, the second host owner remains audible, and four sequential render
  blocks are bit-identical to the combined Studio lane projection without host
  automation or patch mutation;
- editor audition keybed: the shared Forge keybed is mounted in the VST3
  Audition page with physical keyboard and primary-pointer input. Per-owner
  holds map to distinct bounded plug-in user-range note identities on channel
  15, overlapping host notes keep independent exact lifetime, pointer sliding
  transfers ownership through the exact old-token release and new-token press,
  and capture/focus-loss/close cancellation publishes deterministic exact
  releases. The editor pedal is owned by the shared keybed rather than the
  host sustain parameter: keybed pedal-down release is latched, pedal-up
  retires only sustained tokens exactly once, retriggered sustained keys keep
  independent old/new user-range lanes, and the held/sustained/released
  readout repaints even when the deferral publishes no note event. Keys use
  non-color physical/latch indicators (a top press chevron plus bottom latch
  bar) in addition to fill state. Host sustain remains scoped to host-owned
  note identities: it neither captures nor reinterprets plug-in-generated
  editor audition lanes, while overlapping host notes still defer and lift
  normally. A 17-key press/release cycle remains two bounded 17-event batches
  with zero audio-callback allocator calls, no patch mutation and no host
  edit/undo events;
- editor audition octave range: Z/X shift the keybed base octave and affect
  only subsequent attacks. A note held across transposition keeps the pitch,
  token and bounded user-range note identity captured at its attack, so its
  later note-off retires the original key rather than the transposed key.
  Octave selection is clamped at -1/9; physical key 127 remains playable at
  octave 9, key 128 and above are consumed as keybed input but rejected
  without an attack while the exact shared range error is painted in the
  keybed status, key 0 remains playable at octave -1, and shared keybed
  geometry omits out-of-range keys rather than presenting inert targets.
  Octave changes and rejected keys emit no host automation, patch mutation or
  undo/edit publication;
- editor audition velocity accents: the touch surface's Soft/Hard selections
  are keyboard-focusable editor-local controls. Opening the Audition page
  focuses the touch key control, Tab/Shift+Tab traverses key, velocity, Soft,
  Hard and Hold, and Space/Return activates the focused control. Selecting
  Soft (velocity 48) or Hard (velocity 104) changes only subsequent audition
  attacks: a held attack keeps the velocity captured at its note-on and later
  retires through its original exact token. These attacks/releases remain
  independent from overlapping host-owned notes and produce no patch mutation,
  host edit or undo event;
- editor audition pressure: while the primary pointer holds a keybed key,
  vertical movement inside that key is normalized as editor-local pressure
  (top `0`, bottom `1`); the initial press itself leaves pressure inherited
  from the host lane until an explicit vertical gesture. The value is
  serialized beside audition note commands as adapter-local performance input
  rather than host parameter automation:
  plug-in-generated audition lanes consume the override, simultaneous
  host-owned lanes continue consuming the host pressure automation lane, and
  the shared engine remains the single DSP implementation. Pointer release,
  capture cancellation, close and focus loss publish an explicit pressure
  reset with the exact held-token release; after reset the audition lane again
  follows host pressure. The interaction writes no host parameter, patch,
  undo or edit event. This validates the adapter-local gesture only and does
  not claim pressure-sensitive hardware or OS accessibility support;
- compact LFO cycling and fixed spoken preview: the VST3 Modulation page uses
  the shared compact shape/division cycle projections rather than host-side
  scan logic. Compact controls visibly preview the next enabled canonical
  value before activation, forward/backward activation applies the exact
  shared `target_wire` once through the canonical draft edit path, disabled
  candidates are skipped, and a lane with no enabled target exposes no wire
  and is non-mutating. The read-only waveform preview paints the owning LFO
  identity plus the shared spoken shape/rate and cycle-span text as fixed
  120 BPM analysis metadata; this is not host transport playback frequency
  and no OS screen-reader plumbing is claimed. Each compact activation keeps
  existing host gesture pairing: exactly one dirty restart, no host
  automation and no additional undo/edit publication;
- shared LFO coarse/fine increments: the VST3 Modulation page consumes the
  shared increment-strip contract carried from IF-RATE-52 plus the synchronized
  division-order evidence carried in input J
  (`5c34abcd12a26609ee536f21752c46f3074a8cbe`, consumable VM tree
  `de112b6c9ae2bb7316b15af2127f41aa747c4940`). The exact shared increment-strip
  section is byte-identical to that input (section SHA-256
  `48059eae83d5ec4b33659c6b44930448709a1e5bd2cb75c2622d4218f3597d9b`), while
  the host renders all four supplied lanes rather than reconstructing targets
  locally. Musical divisions are ordered slowest to fastest by exact canonical
  960-PPQ tick duration across straight, dotted and triplet choices; equal
  durations retain canonical descriptor order. Ordering is musical and remains
  available when host tempo is missing. Valid host tempo adds presentation-only
  seconds/Hz conversion evidence without changing order or target wires. A
  pointer, Enter or Space activation writes only the supplied non-null
  `target_wire` once through the canonical local draft edit path: coarse rate
  targets `lfoN.sync` for musical divisions or `lfoN.rate` in free mode, and
  fine rate always targets `lfoN.fine`. Opposite increments restore the opening
  wire when no unrelated edit intervenes. Disabled division endpoints, free/fine
  scalar endpoints and less-than-one-step partial positions expose no target,
  remain visibly dimmed and non-mutating, and preserve their shared focus slots
  plus explicit reasons in host inspection state; a structural rate pattern
  disables coarse rate while the canonical fine increment remains active. The
  host presents tempo-dependent conversion rows as explicitly unavailable when
  no usable host tempo has been published rather than treating the standalone
  120 BPM starting context as host evidence; valid host tempo and transport
  state are supplied read-only by the host-tempo caption integration below.
  Musical position/PPQ wiring remains outside this presentation contract.
  Each increment is one atomic patch edit with exactly one dirty restart and
  no host automation, host-ID expansion, DSP fork or platform accessibility
  claim;
- compact LFO overflow scrolling: when the byte-exact shared compact LFO
  section exceeds a small two-column or one-column viewport, the VST3 adapter
  lays it out at the full shared logical height inside the visible panel rather
  than shrinking hit targets or dropping the section. Host-owned clipping and
  wheel scrolling reveal the overflow, pointer hit routing is confined to the
  visible panel, and keyboard focus traversal scrolls the focused control into
  view. This is adapter presentation state only: it writes no patch, host
  parameter, undo or DSP state;
- host-tempo LFO rate captions: the VST3 processor publishes only
  canonical-validated process-context tempo bits, independently supplied
  playing/stopped state and a revision through lock-free atomics. While valid
  tempo evidence exists, the editor supplies that real BPM and transport state
  to the shared LFO section: fixed triplet/dotted captions match the input-E
  conversion grid at 60, 112 and 180 BPM, transport playing/stopped is
  distinct, free rates remain tempo independent, and structural rate patterns
  still report no single fixed rate. When tempo evidence is missing, outside
  the canonical range or invalidated by a newer context, the shared
  host-neutral unavailable adaptation removes tempo-dependent Hz,
  seconds/tick conversion and division-label suffixes instead of presenting
  the standalone 120 BPM starting context as host evidence. Transport remains
  playing/stopped when the host supplied that state independently and is
  explicitly unavailable when no transport context exists; free-rate seconds
  remain visible because they are tempo independent, and free nearest-sync
  remains explicitly unavailable. The adaptation is presentation-only: it
  writes no patch, gesture, host automation or undo state, is not a second
  modulation clock, does not wire PPQ position, and does not claim OS
  accessibility plumbing;
- free-LFO nearest-sync inspection: the VST3 Modulation page consumes the
  byte-exact integrated shared `lfo.rs` carried by PL-SYNCNEAR input J
  (`7e512fd4e2f97c3a1984f9b4fe2db8034e59b3a3`, consumable VM tree
  `b7a1fc8d08dc388afd27095cc533f45cf1baa751`; file SHA-256
  `e6f8e1640d6cea1c629eca120b1382acf0681cf3db8e11b7aa9bed964e9e872f`) and
  selectively imports only the paired-period/nearest-sync validation surface;
  unrelated filter-interval scope in that input tree remains unconsumed. The
  audio processor publishes the newest VST3 process-context tempo bit pattern,
  playing/stopped state and a revision through atomics only, after canonical
  `TempoBpm` validation.
  While the newest process context supplies a usable tempo the editor composes
  the cohesive shared LFO view with that BPM and the current playing/stopped
  transport state, so the paired period row and free-rate nearest-sync row
  share one presentation clock. When the newest context omits the tempo flag
  or the value is outside the canonical range, the adapter applies the shared
  unavailable adaptation described above; for the free nearest-sync row that
  adaptation is equivalent to composing the shared pure calculation with
  explicit `bpm=None`. The last published value is discarded by the first
  newer process context without a usable tempo rather than fabricating the
  120 BPM default for that preview. If no newer
  process callback arrives, the last published value remains available; the
  adapter does not infer tempo loss by wall-clock timeout. The shared machine
  alone chooses the nearest division, resolves exact ties toward the
  longer/slower division and formats signed timing error; inspection remains
  read-only with no gesture, patch, host-automation or undo publication. The
  atomic revision only triggers repaint of host-owned pixels/accessibility
  text; it is not a second modulation clock, does not alter free-running LFO
  DSP phase, and does not claim PPQ position, time-signature state or OS
  screen-reader plumbing;
- composite oscillator pitch entry: the VST3 Oscillators page consumes the
  byte-exact shared `pitch.rs` presentation/parser and oscillator presentation
  from input E (`c284c6bf10e59226d66a2072e2a32a941cca919e`, VM tree
  `f4123a2263aa3192cd7c14439b83ec57be93e74b`), plus byte-exact pitch vector
  struct/helper/validation/test-assertion blocks; unrelated matrix scope in
  that input remains unconsumed and the cents parser arms are integrated
  selectively into the newer control parser without changing LFO period or
  cutoff-note behavior. Ctrl/Command activation on either oscillator detune
  readout, or unmodified Enter while focused, opens the canonical exact-entry
  overlay. Composite input such as `+0st25.00ct`, decimal semitones, cent
  units, bare cent numbers and decimal commas write the same normalized wire
  as the native instrument; signed lane readouts use `-0st25.00ct`/`+1st0.00ct`
  forms and spoken text expands units. Negative/out-of-range values for the
  canonical nonnegative detune control, grouping-shaped `1,000 cents`, signed
  component pieces and malformed text reject without mutation and remain
  retryable. Every accepted commit is one atomic structural transaction with
  exactly one dirty restart and no host parameter automation gesture because
  oscillator detune has no host-backed automation ID. Sparse cancellation,
  byte-identical host state replacement staleness, state reload and the
  append-only 14-ID automation table are machine-validated;
- structural reset/text-entry trace comparison: from byte-identical explicit
  `polyphony=17` state, a rapid center double-click on the Voice polyphony
  integer lane and transactional exact entry of `32` both restore the canonical
  default, resave byte-identical session state and emit exactly the same
  one-event `restartComponent(kParamValuesChanged)` host trace. Both paths are
  structural, so measured host begin/perform/end parameter gestures remain zero
  and the append-only 14-ID automation table is unchanged;
- exact free-LFO period entry: the enabled continuous LFO rotaries expose the
  same adapter-owned exact-entry overlay as other canonical scalars through a
  host-reserved Control/Command readout click or unmodified Enter while
  focused. The VST3 Modulation exact-entry path passes the user's text
  unchanged into the canonical shared `ScalarTransaction`; it does not
  pre-convert `ms` or `s` at the host boundary. For `lfoN.rate` only,
  explicit period input is reciprocal frequency input: `500 ms` commits 2 Hz,
  `2 s` commits 0.5 Hz, and descriptor endpoints accept exactly 25 ms/40 Hz
  through 100 s/0.01 Hz. Bare numbers and `Hz`/`kHz` text remain frequency
  input. Out-of-range periods, zero, negative or nonfinite input, invalid
  suffixes such as `500 msec`, and ambiguous comma grouping such as `30,000 ms` are
  refused without mutation. Musical synchronization and structural rate
  patterns own timing, so period entry in those modes is also transactional
  nonmutation. Every accepted entry is one canonical local transaction that
  publishes exactly one dirty restart and no host automation gesture; LFO rate
  still has no host parameter ID. A host/state replacement or structural
  supersession while text entry is open invalidates that transaction, wins the
  race and is not overwritten by a stale commit. Component state recall
  restores the committed canonical Hz state byte-exactly. The shared
  period-entry control/vector surface is consumed selectively from input U
  (`ee8beed850b4c3be7901bf8cbec23a426d12211d`, consumable VM tree
  `eb8865a905db8e6aa48a0e46f451d011c45d8708`, with IF-PERIODENTRY-59 pin
  `d4c8f04a6b7fb508c732ab49ee43d48ca3e2d6d2`); unrelated synchronized
  division-stepper ordering production in that input tree remains unconsumed;
- exact synchronized-division cycle fitting: the VST3 Modulation page consumes
  the selective byte-exact fit production block, canonical division-table
  helper and 12-case vector block from IF-SYNCFIT-64 input L
  (`e16021123758ba3be77039b1c5730589535b9bcc`, consumable VM tree
  `ef02fe4963de2fb66a028b598ac1bb270c8f9bc7`); unrelated synchronized division
  stepping, keyboard-frequency scope and the evidence-only reference UI tree
  remain unconsumed. Focused Enter or Control/Command activation on a fixed
  synchronized division lane opens a host-owned `<cycles> in <beats>` overlay.
  The cycle count is a positive integer and the beat span is a positive integer
  or exact positive numerator/denominator; the host never derives the query
  from float seconds or tempo. Exact matches such as `4 in 1` → `1/16` and
  `3 in 1/2` → `1/16T` commit the shared canonical wire once through the local
  structural patch path. A miss only displays shorter/faster and longer/slower
  adjacent canonical divisions and exact resulting cycle counts without
  writing; explicit Up/Down selection plus Enter commits one alternative.
  Malformed/zero input, free-running LFOs, rate-pattern ownership and stale
  structural replacements are nonmutating. LFO division remains outside the
  append-only 14-ID host automation table and emits no host automation gesture;
- paired synchronized-division fitting: the same VST3 overlay consumes the
  selective byte-exact paired-fit production block and 15-capture/10-mutation
  vector block from IF-FITPAIR-66 carried in input D
  (`4dd3f33ce1cc75e69d46f9826a9abf287bc778de`, consumable VM tree
  `86b8d39e7afd67dca21518822d5d5e52568845dd`, verified unchanged in input D pin
  `7644c5b233cc7f30868f865459d76fe93fe03f4c`); the unrelated IF-CUTOFFNOTE
  cutoff-pitch display scope and evidence-only reference UI tree remain
  unconsumed. The host-owned syntax `l1 4 + l2 8 in 1` requires explicit LFO
  identities. First Enter captures the shared paired preview without writing
  and displays exact target divisions plus the least-common-tick shortest
  common repeat (`240` ticks/`1/4` beats for L1 `1/16` plus L2 `1/32`).
  Misses display each side's exact or adjacent shorter/faster and
  longer/slower divisions as read-only explanation from the embedded shared
  views. Second Enter is the only commit activation; the shared
  commit-control view supplies current enabled/error state before the atomic
  commit machine writes both canonical sync wires in one local structural
  revision while leaving fine unchanged. If either side is a miss, even an
  exact opposite side is not
  applied; malformed input, active rate-pattern ownership, incompatible
  targets, selective captured-state staleness and structural replacement all
  reject before publication. Committed state round-trips byte-exactly, both
  LFO identities remain structural patch state outside the append-only 14-ID
  host automation table, and no host automation gesture is emitted;
- paired common-span alternatives: the VST3 paired-fit overlay consumes the
  selective byte-exact paired-span production block, 15-case vector block and
  test assertions from IF-PAIRSPAN-68 input J
  (`757d478aa921253855f3e1819f2a3ee233b53a33`, consumable VM tree
  `c281abfc7551a681550f41e25345007a6a3d32e2`); the unchanged evidence-only
  reference UI tree and unrelated upstream scope remain unconsumed. For
  `l1 4 + l2 8 in 7/8`, the first capture displays the exact smaller
  `3/4`-beat assignments (`1/32D`/`1/64D`) and larger one-beat assignments
  (`1/16`/`1/32`) without writing and preserves requested counts `4`/`8`.
  Up/Down explicitly selects the shorter or longer span; Enter then
  recaptures the unchanged cycle counts at that exact span through the shared
  paired-fit machine and commits both canonical identities atomically. Raw
  host tempo bits captured with the preview must still match at activation,
  even though the arithmetic is tempo-independent, so changed tempo evidence
  refuses without mutation. No-common input is explicit and read-only;
  alternatives outside the host `u64` entry representation refuse rather than
  truncate. State reload, the 14 append-only host automation IDs and the
  zero-host-gesture structural boundary are machine-validated;
- captured synchronized-to-free conversion: the VST3 Modulation page consumes
  the byte-exact shared conversion machine/view/helpers and exact 14-case
  vector block from IF-SYNCHOLD-61 input D
  (`78a8d61fbf9d9817b9cd5b155ffda668ab541bef`, consumable VM tree
  `ce9a549eb3120972b63186b2094792d4f6c41a6d`); unrelated synchronized
  division-stepper scope carried by that tree remains unconsumed. Fixed
  synchronized LFOs expose a compact control beside the nearest-sync row. The
  first explicit activation only captures a fresh non-mutating preview using
  exact current host-tempo evidence and the division base rate; it never uses
  the 120 BPM display fallback as write evidence. A second explicit activation
  commits only while the bitwise host tempo token, captured division,
  free-rate and fine wires and captured host full-replacement generation still
  match, writing `lfoN.sync=free` plus the paired normalized `lfoN.rate`
  through the shared machine in one atomic patch replacement with exactly one
  dirty restart and no host automation gesture. Restoring session state is a
  new replacement generation even when all displayed conversion controls match,
  so the stale pending confirmation is discarded without writing and a fresh
  capture may retry explicitly. The cancel control discards the preview
  without mutation. Missing/invalid tempo, a changed bitwise tempo, stale
  division/fine/rate state, active rate ownership and canonical free-rate
  range overflow reject before writing and preserve the synchronized state.
  The adapter stores exact shared label/value/help/error strings for
  inspection evidence but does not claim OS screen-reader objects. LFO
  rate/sync remain structural patch state outside the append-only 14-ID host
  automation table;
- synchronized-LFO ratio readout: the VST3 Modulation matrix consumes the
  selective exact ratio model and 15-case vector block from IF-SYNCRATIO-62
  input D (`8514a11e2c49e51e3e03314b9a17cacbc8dfa423`, consumable VM tree
  `842592cd0700dab68d170b6d645d9d5136e2a991`, vector SHA-256
  `6b008522f23fa4dc907fe5e1045b5cd0c70d00c60d62466b61fc4e72b1c2c480`);
  unrelated interface scope and the evidence-only reference UI tree remain
  unconsumed. The host scans ordered distinct LFO pairs and mounts the first
  available shared ratio as a fixed read-only row between matrix status and
  the scrollable rows in both wide side-by-side and narrow selector layouts.
  The concise row exposes the exact reduced first-LFO-period:second-LFO-period
  ratio plus first shared cycle in ticks/beats; canonical fine participates
  through exact binary rational arithmetic without converting large integer
  components through lossy floats. Missing host tempo does not block the
  tempo-independent beat ratio; explicitly supplied invalid host tempo remains
  rejection evidence and omits the ratio rather than being erased or replaced
  with a fallback. Free-running
  or rate-pattern-owned LFOs are explicitly not applicable, and incoming host
  state replacements refresh the readout without a parameter gesture. The row
  has no hit target, patch write, undo transaction, host parameter ID or host
  automation event; OS screen-reader plumbing is not claimed;
- synchronized-LFO phase-pair readout: the VST3 Modulation matrix consumes
  the selective exact phase-pair model and 12-case vector block carried by the
  input-J compatible successor (`5c34abcd12a26609ee536f21752c46f3074a8cbe`,
  consumable VM tree `de112b6c9ae2bb7316b15af2127f41aa747c4940`, vector
  SHA-256 `490d6caca45283d4fcd9ac87e53ed4bad5194311b32ba01d903b8c9d4214d935`);
  boundary-range enumeration, linked-filter/patch-diff scope, unrelated
  interface scope and the evidence-only reference UI tree remain unconsumed.
  The processor publishes exact integer 960-PPQ host project ticks through
  lock-free atomics when the supplied musical position is exactly representable;
  missing or fractional tick evidence is explicitly unavailable rather than
  rounded. The editor scans ordered distinct synchronized pairs and paints the
  shared positions plus inclusive next simultaneous boundary beside the ratio
  row. Negative pickup positions wrap exactly, seeks/transport discontinuities
  refresh through the visual revision path, valid tempo changes do not affect
  grid positions, missing tempo remains nonblocking and invalid supplied tempo
  omits the inspection. Incoming host state replacement refreshes structural
  divisions; matrix keyboard/scroll navigation and the row itself perform no
  patch write, host parameter gesture or automation event. OS screen-reader
  plumbing is not claimed;
- filter frequency inspection: the VST3 filter inspector consumes the
  byte-exact standalone frequency-inspection block from IF-BANDS-55
  (`f45fa8433c8ce653f54d6d3f7ebcf20c1298b037`, consumable VM tree
  `58ad08708cafae951e727cac47bbbdc063d844ad`; extracted block SHA-256
  `818cbcec38f3e3dee1f770f1321e668cf4566af397f498164dcf489f1c277ab6`). At
  that inspection boundary the cutoff-ruler/editing portions were not yet
  imported; they are covered by the following ruler entry. The host paints the
  shared concise octave-band/nearest-pitch/signed-cents text on the existing
  response axis and stores the supplied accessibility text in host inspection
  state. The values are derived only through shared `frequency_inspection`
  from the same canonical cutoff parameter: hertz and cents keep physical
  units, normalized host automation identity is unchanged, generalized note
  positions such as `D#10` are presentation rather than MIDI note events, an
  off filter remains explicitly inactive while retaining mathematical
  inspection, and non-finite/non-positive frequencies are explicitly
  unavailable rather than approximated. PL-CUTOFFNOTE-102 consumes the
  IF-CUTOFFNOTE-67 input-D inspection update (`7644c5b233cc7f30868f865459d76fe93fe03f4c`,
  consumable VM tree `c4e5f2ba89564be68c0cf2bb2319a3331754e436`): sparse
  implicit filter1/filter2 1 kHz defaults inspect as `B5 +21.31ct` without
  materializing patch overrides, machine-readable `nearest_tie`/`tie_policy`
  state is exposed, exact half-cent positions resolve upward (`A#4 -50.00ct`)
  while signed cents remain relative to the resolved note, descriptor endpoint
  cases are vector-covered, and real `setParamNormalized` host writes repaint
  inspection without creating any inspection gesture. Inspection is read-only:
  clicking or repainting it writes no patch, host automation, undo or edit
  event, and rounded pitch/band text is never written back to cutoff. The
  IF-CUTOFFNOTE reference `rizz-ui` tree remains evidence-only and unconsumed.
  OS screen-reader plumbing is not claimed;
- filter physical-frequency ruler: the VST3 filter page consumes the shared
  IF-CUTOFF-53 ruler contract (`5f19504450ee21d963183a1ac5efcac4247b6f4b`) as
  carried together with the already-consumed inspection block in the
  byte-exact IF-BANDS-55 integrated `filter.rs`
  (`f45fa8433c8ce653f54d6d3f7ebcf20c1298b037`; integrated file SHA-256
  `c04801cf165a24c06c035abcf99990370244260d0aa02a334d4c39cdbc650b44`). Fixed
  20 Hz through 20 kHz landmarks are painted read-only at their supplied
  logarithmic positions. Only the cutoff landmark edits canonical state, and
  it uses the existing host-backed `filter1.cutoff`/`filter2.cutoff`
  automation IDs rather than new parameter IDs or local-patch replacement.
  Pointer input captures the pointer, converts same-unit horizontal travel
  through shared `filter_frequency_axis_travel`, and adds normalized axis
  travel without a physical-Hz round trip, so equivalent logical travel is
  scale-invariant. Unshifted horizontal arrows remain one-cent fine movement;
  unshifted Up/Down commit strict one-semitone normalized-axis pitch steps and
  Shift+any arrow commits a strict one-octave normalized-axis pitch step using
  the byte-exact IF-KEYFREQ-65 shared implementation
  (`59fad9f26a834b9a974903b0c8104b8ae6f842c6`, consumable VM tree
  `c787d0d8aa8cb48d0293f46d03f78cdca8e8b656`). Strict pitch steps preserve the
  opening cents offset rather than rounding through note names or physical-Hz
  text, accept exact endpoint landings, and reject endpoint overflow before
  mutation or host `beginEdit`; the refusal is painted as nonmutating and
  leaves later valid input available. Continuous movement endpoint saturation
  remains exactly normalized zero/one. Every pointer drag and successful
  keyboard increment is a balanced host `beginEdit`/`performEdit`/`endEdit`
  gesture, including a continuous endpoint no-op (which performs no edit).
  Escape, host capture loss, focus
  loss and host-reserved modifier takeover cancel through the shared rollback
  transaction and restore the exact opening representation before `endEdit`.
  Rollback termination consumes the selective byte-exact IF-ROLL-56 shared
  state/vector blocks carried by input L (`e16021123758ba3be77039b1c5730589535b9bcc`,
  consumable VM tree `ef02fe4963de2fb66a028b598ac1bb270c8f9bc7`): rollback
  inspection is read-only, exact-reversal commit is the shared semantic no-op,
  and sparse implicit cutoff state remains implicit rather than materializing
  an explicit `filterN.cutoff` patch override; the thirteen byte-exact
  IF-KEYFREQ shared vectors validate the same sparse cancellation distinction
  for strict pitch steps. Incoming host replacement makes
  the open gesture stale; further input or cancellation performs no stale
  restoration, the replacement value wins, and `endEdit` still balances the
  original `beginEdit`. An off filter paints the supplied disabled reason and
  disabled inspection state, does not capture or mutate, and keeps its shared
  focus slot/accessibility metadata in host inspection state. Native
  platform accessibility objects remain unclaimed;
- cutoff note entry: PL-CUTOFFENTRY-104 consumes IF-CUTOFFENTRY-69
  (`1f55b7c85b1253a91b8bbf664eb00d3539685c73`, consumable VM tree
  `94d35d1f8a40beb282724d91244a3f36704d6514`; reference UI tree evidence-only)
  for the two existing host-backed cutoff exact-entry fields. The shared
  parser accepts note spellings such as `A4+25ct` and `Bb2-10ct`, normalizes
  flats/cross-octave spellings, exposes exact/canonical frequency and signed
  wire-roundtrip pitch error in machine evidence, rejects ambiguous
  octave-less notes, malformed signs and out-of-range pitches without
  mutation, and leaves numeric/unit frequency entry unchanged. In the actual
  VST3 editor each successful commit is one balanced
  `beginEdit`/`performEdit`/`endEdit` gesture on the existing cutoff
  automation ID, with no new parameter identity. A host write during the open
  entry wins without stale perform/writeback while the gesture still ends;
  cancellation restores the exact opening representation and sparse implicit
  cutoff state remains implicit. Unrelated upstream pitch/readout scope is not
  consumed;
- narrow filter cutoff traversal: on a single-column Filters page, keyboard
  traversal can move between the two adapter-local filter presentations.
  Shift+Tab at the visible cutoff reveals the other filter with its cutoff
  focused; forward Tab wrapping after the final visible control does the same.
  This is navigation only: it writes no patch state, host automation, undo or
  parameter gesture, preserves the 14 append-only automation IDs, and keeps
  the read-only two-filter interval mounted in the revealed status row;
- compare patch-diff inspection: the VST3 compare panel consumes the selective
  byte-exact IF-PATCHDIFF-42 shared `compare.rs`, vector, test and vector-example
  wiring from pin
  `d422b3614211ad67db3fc32f04ec63cc90767c39` (consumable VM tree
  `62f81098f9d0b1aeb800da3ec983f990738b8586`; evidence-only UI tree
  `81c6fe8dae3af2742a46d825360c5655197b1ce7` not imported). Edited controls are
  grouped in stable shared section order with canonical concise rows and painted
  patch-level accessibility text. The host-owned filter box passes raw text to
  shared key/section/caption matching, including case-insensitive captions and
  explicit zero-match edited state. A visible row jump closes inspection, reveals
  the owning page/section and focuses the canonical control without any patch
  mutation, restart, undo or host parameter write; automation IDs remain the
  append-only 14-ID table. OS screen-reader objects are not claimed;
- collapsed oscillator/LFO traversal and modal focus restoration: narrow O1/O2
  and collapsed LFO1-LFO4 presentations are keyboard-traversable peer pages in
  shared focus order. Narrow modulation traversal continues from LFO4 into the
  matrix and back to LFO1, landing on the first canonical row control. The
  factory browser owns pointer input ahead of underlying page chrome while
  open; dirty-replacement cancellation restores the shared originating row
  cursor plus search focus, and compare close restores the compare entry.
  These paths are navigation/cancellation only and preserve patch state,
  automation IDs and zero host parameter gestures;
- two-filter interval readout: the VST3 Filters page consumes IF-BANDPAIR-58
  at input J (`7e512fd4e2f97c3a1984f9b4fe2db8034e59b3a3`, consumable VM tree
  `b7a1fc8d08dc388afd27095cc533f45cf1baa751`; reference UI tree
  `11c81015d1cb5fef8fbe82ff81ce0e5a6f4f3fc7` evidence-only). The integrated
  shared `filter.rs` is byte-exact at SHA-256
  `201fd1a3136767966c1199de34d3acbc8fa4b5fb550bf8f7bbead3e3622eb8a8`; only the
  exact twelve-case pair-interval vector block was consumed from the broader
  input-J vectors, leaving unrelated future envelope/pitch/ruler/bank/macro/
  automation scope unconsumed. One read-only filter-2-relative-to-filter-1
  readout is mounted in the first visible filter status row and remains
  present in narrow single-column F1/F2 geometry. Shared state and text are
  used without host-side rederivation: `F2/F1 +1 oct · +12 st · ×2`, reversed
  `F2/F1 -1 oct · -12 st · ×0.5`, bypassed mathematical comparison such as
  `· F2 bypassed`, and invalid cutoff unavailability are exact shared
  presentation states. A real host `setParamNormalized` cutoff write followed
  by the visual timer repaints the interval, while inspection activation or
  repainting writes no patch and emits no host automation. The append-only
  host automation table remains the existing 14 IDs. Native OS accessibility
  objects are not claimed;
- linked filter transpose bounds: the VST3 Filters page consumes
  IF-FILTERSPAN-71 through input J (`5c34abcd12a26609ee536f21752c46f3074a8cbe`,
  consumable VM tree `de112b6c9ae2bb7316b15af2127f41aa747c4940`; reference UI
  tree `81c6fe8dae3af2742a46d825360c5655197b1ce7` evidence-only). The selective
  shared linked-transpose section is byte-exact at 12,267 bytes/SHA-256
  `da424db0ffcaf8befc91f4415fae3b11991b1826a086ec22248a997d5cf49a07`; the exact
  11-case vector object matches input J at canonical sorted-key UTF-8 SHA-256
  `16503190d38edf45e24eb089d435b23c8b21d8a1a35c574f4f61b24e8c64926b`. The first
  visible filter status row mounts exact shared text such as `F2/F1 +24 st ·
  linked ≈-53.51 st..≈+42.08 st` beside the existing interval readout. Wheel
  input commits fixed semitone steps and horizontal drag captures opening
  cutoff wires for a release-time joint transpose. Commit always revalidates
  both normalized cutoff wires and host-write generations and uses the shared
  atomic edit validator; stale host automation or endpoint overflow rejects
  before either write or host gesture. Success brackets both existing cutoff
  automation gestures as begin/begin, perform/perform and reverse-order
  end/end, preserves detune within representation error, writes no structural
  patch JSON and adds no automation ID or DSP fork;
- envelope time ruler: the VST3 ADSR preview reserves a bottom ruler strip
  inside the existing shared preview rectangle. Cumulative physical labels are
  derived from shared normalized attack/decay/release handle positions
  multiplied by shared preview total seconds, so the default factory shape
  paints exact boundary evidence at 5.0, 205.0, 455.0 and 655.0 ms beside
  uniform minor axis ticks. The same normalized tick positions survive
  expanded and compact host resize, endpoint labels remain inside the strip
  while interior drag landmarks have collision priority, and rotary hit widths
  remain at their existing expanded/compact bounds. Painting and resizing the
  ruler write no patch, undo state, host parameter gesture or automation event
  and preserve the 14 append-only automation IDs;
- bipolar modulation travel: continuous rotary destinations consume
  `Draft::modulation_travel` directly and paint the shared low/base/high
  normalized bounds as a thin outer travel ring. The low-to-base and
  base-to-high spans use separate colors, a radial base landmark preserves the
  unmodulated position, and endpoints at normalized zero or one use distinct
  clipped-extent landmarks. Machine evidence covers the factory bipolar
  low/base/high positions 0.18/0.50/0.82, an inverted constant-via-velocity
  route clipped at zero with negative-only travel, the positive route clipped
  at one with positive-only travel, and unchanged normalized positions after
  expanded-to-compact resize. The overlay moves no rotary hit bounds, writes no
  patch or host automation and preserves the 14 append-only automation IDs;
- matrix destination inspection and deletion focus recovery: the VST3
  Modulation page consumes the byte-exact IF-MATRIX-12 shared VM contract
  (`c284c6bf10e59226d66a2072e2a32a941cca919e`, consumable VM tree
  `f4123a2263aa3192cd7c14439b83ec57be93e74b`) to render read-only routes
  grouped by canonical destination below the canonical matrix rows and Add
  control. Inspection entries preserve matrix-slot order inside each
  destination group and expose the shared signed effective/preset depth text;
  activation focuses the original row's source control without reordering
  routes, reconstructing via/depth state, writing the patch or publishing host
  automation. Route deletion passes exact pre/post slot membership through the
  shared recovery contract and lands on the surviving row source control (or
  Add only when no rows remain), never another destructive Remove button, so
  repeated Enter/Space cannot erase a route chain. Structural deletion keeps
  canonical survivor rows and normalized `matrix.N.depth` override wires
  intact, clears only the removed slot override, emits exactly one dirty
  restart with no host parameter gesture, and the pre-removal structural
  session state restores exactly. Host-owned undo publication, scrolling,
  native focus objects and platform accessibility remain outside the shared
  VM; no DSP or host-ID semantics changed;
- matrix slot occupancy presentation: the VST3 Modulation page consumes the
  selective byte-exact occupancy implementation/vector/test blocks from
  IF-MATRIXSLOT-78 (`e04c62b00eae8c38af3e194f7fe69f8fa2569ea7`, consumable VM
  tree `c477a5e561c5bdd6204cbb59e2978d69ee4c63ec`; implementation block
  SHA-256 `654b4fe717fad0899d67b4e406ccaffff18cef04005a9bd6ad7af12297ce3693`,
  vector block SHA-256
  `1f5f87f9a7374d9dcf25f8197243259840e313b07112210b1c8ea5fe37a9fd0c`, test
  block SHA-256
  `ed02de2fab13a4ca8f08c2d268b9e92e0faea96ea96be2c1b6d00ef8cf7ec1d2`). Because
  matrix-route diff scope remains unconsumed, the small exact canonical
  effective-depth helper required by the occupancy contract is carried
  selectively (SHA-256
  `f66daf7942c8f3f4ebe92344a945fa91473d7829044854d60c541494e3d92665`);
  unrelated interface scope and the evidence-only reference UI tree remain
  unconsumed. The host paints all sixteen slots in stable numeric order
  beneath the existing matrix rows and destination inspection inside the
  existing scrolling viewport, with free slots explicit. Enabled,
  depth-zero and override-disabled causes plus exact preset/effective depths
  are visible. The rows are read-only painted evidence: they add no hit
  target, focus stop, editor, patch write, undo path, host parameter gesture
  or automation event, and no OS accessibility object is claimed. Machine
  evidence covers the shared four-route fixture, zero host events,
  byte-identical state after scrolling and the unchanged append-only 14-ID
  automation table;
- paired matrix depth presentation: the VST3 matrix occupancy rows consume the
  selective byte-exact paired-depth implementation/vector/test blocks from
  IF-MATRIXDEPTHPAIR-105 (`e3b2387ec746dad3c5d814673e8a00eefa640ed4`,
  consumable VM tree `3e0739053c0e56405d0a5729beda1db126809355`;
  implementation block SHA-256
  `85bd5c0cebcdef89f4426114a1809f7a598cbb4e660127451e6f17ca6ffa85ce`, vector
  block SHA-256
  `7d76405d8247d875a0735d86a8f9bddb485b058902ffd62bc96c2b478f8641cd`, test
  block SHA-256
  `5ddb34eb0b91aea37fd2673d84252ed384973437827e4e40207fb88c96825ada`).
  Unrelated interface scope and the evidence-only reference UI tree remain
  unconsumed. Each occupied occupancy row now paints the shared exact paired
  text: preset-only rows say the preset depth is effective with no override;
  override rows report both preset and physical override depths; and a
  zero-physical override wins over a nonzero preset instead of falling back.
  Machine evidence covers normalized wire `0.8` as exact physical
  `0.6000000000000001`, wire `0.5` as exact zero, empty slots, stable slot
  identity, read-only surfaces, byte-identical state, zero host events and the
  unchanged append-only 14-ID automation table;
- velocity-routing visibility: the VST3 matrix scrolling viewport consumes the
  selective byte-exact velocity-routing implementation/vector/test blocks from
  IF-VELOBLOCK-83 (`5b28a2ef06ded37d1957b76939a6e38735ca74e7`, consumable VM
  tree `cef70263615cd82292c5da10cb4fcfcc84411785`; implementation block
  SHA-256 `b4474ee94650f88d6b535c67024b7ba04a9bd62dca1b6b406afd5d7445e52bc1`,
  vector block SHA-256
  `395704bf9b54967a38af58ce7dd9dae55dd4b44fe35c3179be8d1c7f2b6872e0`, test
  block SHA-256
  `eda273dc7d24550d95cb32272d0874bc26a455791fd47ce529c87c94a84ce598`).
  Unrelated interface scope and the evidence-only reference UI tree remain
  unconsumed. The mounted read-only list paints every velocity-sourced route
  in stable slot order with exact signed six-decimal effective depth after
  override resolution, discloses zero-depth routes as inaudible rather than
  hiding them, excludes non-velocity routes and reports canonical coverage of
  the seven modulation destinations. Machine evidence covers negative,
  positive, overridden and zero depths, stable ordering despite shuffled patch
  rows, the painted empty state, read-only surfaces, byte-identical state,
  zero host events and the unchanged append-only 14-ID automation table;
- channel-preserving native-host note input: channel-aware native instrument
  events retain PCKN channels, the native VST3 event conversion emits them, and
  an actual hosted staged bundle validates monitor-style IDs `0x2003c` and
  `0x207bc` at the same pitch across channels 0/15. Pedal-deferred releases
  lift in lane order, wrong-channel note-offs are no-ops while the matching
  cross-channel notes are active, repeated late note-offs remain no-ops, and
  the native render is bit-identical to direct shared Forge lane rendering;
- pressure/bend under manual glide in a two-note legato slur: a pressure-routed
  patch uses host automation to move `glide.time` from literal zero through
  1.42 seconds and back to zero while overlapping notes 60/64 remain legato.
  Embedded and actual native-host renders are bit-identical to direct shared
  Forge lane rendering, pressure/bend and the manual glide change/reset each
  have independent audible effects. A manual glide pulse reset early enough
  before the second slur note is bit-identical to a clean zero-glide instance
  while remaining distinct from holding glide open, and a post-reset restart
  after an audible pre-reset glide history is bit-identical to a clean
  instance after matched silent timeline advancement;
- pressure/bend phase at a note-on boundary: the actual native Linux host
  matches the Studio monitor adapter bit-exactly when pressure `0.25` and bend
  `+0.5` (normalized host bend `0.75`) arrive at sample zero, exactly with the
  note-on, one sample before it, or one sample after it. Because the native
  host encodes interior parameter events as VST3 jumps, a step already active
  one sample before onset is bit-identical to a step exactly at onset, while
  delaying that step until one sample after onset is render-distinct.
  Same-sample note/parameter input order does not change the boundary phase;
- first-attack expression parity with the input-H Studio monitor contract: a
  cold attack receives the resolved last-writer sequence bend `+0.5`, wheel
  `5/127` then `1`, pressure `1`, then the owning-channel reset bend `0` and
  pressure `0` at note-on sample zero or one. The actual native Linux host is
  bit-identical to the Studio monitor projection, a fresh instance restored
  with the warm steady expression state, and a continuously warmed instance.
  Omitting the reset or the final wheel write is render-distinct, so the
  fixture would detect first-writer or missing-reset regressions;
- simultaneous duplicate-step precedence: with a note already sounding from
  sample zero, duplicate native cutoff and wheel writes coincide at sample 64
  and resolve to their last writers (`0.8` and `1`). The actual native Linux
  host is bit-identical across one contiguous 128-sample ABI run and two
  64-sample ABI runs, and both match direct shared Forge rendering of the
  exact step curve. State captured at the end of the coincident-event block is
  identical across the two run shapes and records the last writer for both
  controls; first-writer leakage one sample before the step is render-distinct;
- shared replacement confirmation: factory-row activation now delegates the
  no-op/select/confirm decision to `rizz-vm::forge::replacement` rather than a
  host-local dirty heuristic. A clean same-name activation is a nonmutating
  no-op; the same factory name over edited host state requires confirmation.
  Cancellation preserves the edited patch and host-backed values without audio
  or host automation side effects, and editor detachment/reopen drops the
  pending prompt without applying or rolling back the candidate, while explicit
  cancellation restores the activating row cursor. Confirmation consumes the
  shared pending candidate once through the canonical browser selection path,
  and mutation-sensitive subject invalidation preserves
  host-initiated automation, session restore and preset recall ownership;
- measured sample-peak and clipping hold/reset parity: the native per-instance
  output meter measures actual stereo sample peaks, labels intersample true
  peak unavailable rather than approximating it, keeps exact `1.0` at full
  scale without latching clip, strictly over-range measured output holds
  `clip held` through quieter current output until explicit reset, and reset
  during continuing over-range measurement keeps a truthful corrected baseline
  rather than hiding it. Reset writes no patch, gain, host automation or audio
  state; one instance's reset does not clear another instance's held overload,
  and the reset control remains inside the visible editor width at compact
  geometry;
- 124 BPM D minor short-hook dry float fingerprint: the deterministic `hook`
  draft (root 62/D, natural minor, one bar, seed zero, positive note IDs
  40 through 45) is converted with the exact 960-PPQ constant-tempo map and
  rendered as one bar plus one beat of
  tail at 48 kHz (`116129` frames). The actual native Linux loader, restored
  with the factory patch and a playing 124 BPM transport, matches the direct
  shared Forge render bit-exactly; the comparative FNV-1a float fingerprint is
  `8f3a848c512ef9e5`. This fingerprint is validation evidence for this
  fixture, not an immutable DSP invariant;
- global synced LFO phase across a mid-note host cycle: at 100 BPM a held
  note uses the Studio live position sequence 28800..29999 followed by
  25680..29760. The adapter requests host cycle music, translates active valid
  VST3 cycle fields into an exclusive sample range, and emits the jump inside
  one unsplit 5280-sample host block rather than requiring the host to split at
  the boundary. That embedded render is bit-identical to direct shared Forge
  rendering at those positions, and the actual native host remains bit-identical
  across its transport-split segment sequence. Repeated short cycles and invalid
  cycle ranges are covered at the position-generator level. The post-wrap
  output is distinct from both a continuous-clock reference and an explicit
  gate retrigger reference, identifying the audible change as the transport
  clock discontinuity rather than a gate reset;
- direct oscillator-level native-host steps: at 100 BPM the Studio rack macro
  lane opens `forge.osc1.level` at tick 960 (sample 28,800) and closes it at
  tick 1088 (sample 32,640). Native instrument parameter events are steps, so
  the native VST3 host translates each interior edge with the VST3 jump
  encoding: the previous value at the preceding sample followed by the new
  value at the transition sample. A staged bundle across 1024-sample native
  host chunks is bit-identical to direct shared Forge rendering of the
  corresponding Studio lane on both the upward and downward edges. External
  host-supplied VST3 automation queues remain piecewise-linear input; this
  encoding is only the native host's step-event adaptation;
- non-zero offline render-range automation boundaries: a complete 1024-frame
  offline song carries exact cutoff and oscillator-position steps at samples
  20/150/299/300/301/723/724, a held note from sample 40 and a second note at
  sample 300. Fresh offline instances that render the full prefix before
  capturing non-zero ranges `300..724` and `301..725` are bit-identical to
  the corresponding complete-song slices even when range starts are not
  block-aligned. The exact step at range start is not anticipated, a step one
  sample before the range is already active, the final included sample is
  preserved, and a step at the excluded end does not enter the range;
- native deactivate/reconfigure during release: the actual Linux native host
  checks out Forge at 44.1 kHz, releases a note into an audible tail, retires
  the processor, and reactivates the same instance at 96 kHz and then 48 kHz.
  The first block at each new rate is exactly silent, proving the prior-rate
  release tail is retired rather than transferred across the incompatible
  rate. A fresh note after each reconfiguration is bit-identical to a fresh
  instance restored from the same portable state and advanced through the
  same block sequence. Independent release-extinction measurements scale
  with sample rate within twelve frames, and the final captured native state
  is byte-identical to the restored component/controller state;
- exact-entry glide persistence on a held octave: exact text input of 1.42
  seconds normalizes to `0.71` over the two-second host range, exact zero is a
  distinct persisted session, and both values restore through the actual
  native host. Held overlapping notes 48/72 with a channel-pressure step at
  sample 200 render bit-identically to the corresponding Studio rack lane;
  matching Studio's explicit 1.42-second edit expands M7 to the full
  two-second range, so macro value `0.71` denotes 1.42 seconds there. The
  first note is bit-identical across the two glide sessions, the octave
  retarget is render-distinct, and the pressure step is independently audible;
- cross-consumer portable user-bank recall: an exact recipe-identity session
  whose embedded controls carry a custom edit folds the seven host-backed
  values into the self-contained patch. The plug-in restores it without a
  factory lookup, recalls it on a fresh instance byte-exactly, and renders it
  bit-identically to the corresponding Studio rack lane, including the widened
  two-second glide mapping. The actual native Linux host produces the same
  bits and recaptures its portable state byte-exactly. Missing labels such as
  `My missing reed` remain display identity only; colliding `Silk`/`silk`
  labels retain their distinct embedded edits rather than resolving to Silk or
  any factory preset, and a label-only patch without `set` is rejected without
  mutating the live generation;
- block-size-independent rendering across uniform 32-1024 sample blocks and
  irregular changing block sizes;
- pitch bend through the shared voice path;
- tempo-sensitive host transport feeding and bitwise host project-position parity;
- realtime, prefetch and offline processing smoke coverage, with explicit
  `IPrefetchableSupport` advertisement for hosts that negotiate prefetch;
- 44.1, 48, 88.2, 96 and 192 kHz smoke coverage, including repeated
  reconfiguration of one instance;
- multiple independent instances;
- self-contained session patch/parameter save and reload, including raw patches
  without `preset` provenance, renamed-or-removed preset references,
  active/processing `IComponent::setState` restore through prepared replacement,
  explicit whole-field/partial/malformed envelope classification, rejection of
  invalid envelope controls and invalid/oversized state, preservation of the
  serialized state and bitwise active render after rejection, and bit-exact
  implicit-versus-explicit `Basic`
  defaults with both oscillators active;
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
- RE-INTEROP consumer interchange corpus consumption: exact positive fixture
  bytes load through replacement, render in parity with the shared runtime and
  recall byte-exactly; `env3 -> osc2.pos` via `macro8` keeps canonical depth
  `0.5` from wire `0.75` exactly once while the documented double-expansion
  chains are excluded; a slotless depth override rejects without serialized or
  render-generation mutation, and the schema-valid silent-shrink loss remains
  detectable only through canonical route comparison;
- sparse one-based matrix-route regression across adjacent `Wobble 1/8T` /
  `Flood Lock` program identities: one-based slot 5 remains isolated at slot
  5, `matrix.5.depth` wire `0.75` becomes canonical depth `0.5` exactly once,
  `env3 -> osc2.pos` via `macro8` is the effective destination, serialized
  replacement state preserves the sparse slot/override, both active adjacent-
  preset replacement and fresh embedded recall render bit-identically to the
  shared runtime, and the actual Linux native VST3 loader accepts, restores,
  renders and captures the recalled state byte-exactly;
- native factory-browser bank navigation: previous/next controls and
  Shift+Up/Shift+Down cycle the canonical factory bank order through exact
  shared `bank:"..."` scoped queries, with native Linux evidence that Wobble
  and Bass each filter to 24 matches, Escape cancels bank navigation while
  retaining the pre-navigation query, and cancellation/chooser close make no
  program or parameter-automation change;
- native edited-patch replacement guarding: first row activation over an
  edited/non-factory patch arms Replace/Cancel without mutation, same-row or
  explicit confirmation selects the patch, Cancel/Escape/view focus loss leave
  the opening patch, query, search focus, held-note audio and host automation
  untouched, and immediate host recall invalidates the stale guard without
  being intercepted or overwritten;
- sustained-playback edited-route recall: loading the sparse slot-5
  `env3 -> osc2.pos` via-`macro8` patch while a note remains sustained keeps
  pre-recall `osc2.pos` writeback out of the replacement bank, does not
  transfer or strand the old voice through transport stop, and restarts the
  same two-note history bit-identically to a clean freshly recalled instance;
- native editor resize/reflow input continuity: a captured glide-time drag
  crossing the expanded-to-compact row threshold remains on `glide.time`,
  writes no other host-backed destination, completes as one balanced host
  gesture, and a compact-to-expanded drag lost with the view closes exactly one
  gesture without baseline/current writeback or stale reattached input;
- host-undo cancellation traces: changed-drag cancellation emits the opening
  baseline restoration inside the same complete begin/perform/end transaction;
  unchanged and invalid exact-entry cancellation close one empty transaction;
  valid exact cancellation restores the opening value; editor close and
  host-superseded cancellation close without stale writeback. The trace grammar
  rejects nested begins, performs outside a transaction and orphan end-less
  gestures;
- stale reset-generation replacement regression: the actual editor scalar
  path opens from a loaded normalized `osc1.pos` baseline of 0.62 and is then
  interrupted separately by valid `.vstpreset` patch-container import, host
  component-state replacement and factory preset change (`Rain Chain` to
  `Floor Pillow`). Each target's effective `osc1.pos` is exactly zero, matching
  the canonical descriptor reset default. A retained pre-replacement reset is
  rejected before `performEdit`; when the reset was already performed before
  replacement, the stale commit cannot roll back or overwrite the replacement.
  Exactly one `endEdit` closes the interrupted gesture, no post-replacement
  stale begin/perform event occurs, and the 14 append-only automation IDs are
  unchanged;
- hidden restore before editor creation: a saved Flood Lock state with edited
  scalar and performance values restores through component `setState` plus the
  controller component-state handoff before any view exists. Two production
  editor views then open with distinct native handles, the automation ID/value
  snapshot remains exact before opening, after opening and after playback, view
  creation emits no writeback or undo gesture, and the first keys-60/64 chord is
  bit-identical to the hidden source instance;
- dual-rate wet-instance isolation: two independent wet 44.1 kHz and
  96 kHz instances rendering a global 1/32-synced LFO probe remain bit-identical
  to their own shared ForgeNode live-position references across backward and
  forward transport jumps. The jump fixtures are sensitive to the clock
  discontinuity, both instances remain audible, a Rain Chain program change in
  the 44.1 kHz subject leaves the 96 kHz peer program/patch identity untouched,
  and the peer post-change block remains bit-identical to its uninterrupted
  shared-runtime reference;
- zero-size resize and repeated scale bounds: five host-acknowledged content
  scale changes preserve logical 1280×720 geometry through physical sizes
  2560×1440, 960×540, 1600×900, 1280×720 and 640×360 with one host resize
  request each. Zero-width, zero-height and inverted host `ViewRect`s reject
  without changing the logical/native 640×360 size or painted text, and
  reapplying those last valid bounds repaints a nonblank native editor;
- long Unicode patch-name display: a maximum-length 64-character/68-byte
  UTF-8 patch name is clipped only in painted presentation at character
  boundaries. The wide logical header paints `Résonance Ø — ultra long …`,
  a 480-logical-point compact resize paints the shorter `Résonanc…`, 2x
  content scaling keeps that same compact logical text while doubling the
  native child to 960×1440 pixels, and returning to wide geometry restores
  the longer painted prefix. Painted clipping never writes back into patch
  or session state, saved bytes remain exact, and resize/scale emits zero
  host parameter automation;
- duplicate UTF-8 portable display names in existing `.vstpreset`/session
  embedding: two distinct self-contained files named `Résonance Ø` preserve
  the exact name, ordered first→second→first restore remains byte-exact to the
  selected file, each renders bit-identically to its own embedded patch, and
  malformed duplicate-name input rejects without dirty-state mutation. The
  existing chooser is factory-only with unique display names; no Plugin-owned
  portable-file browser/importer or display-name chooser exists, so no
  chooser UI behavior is claimed;
- literal mono `glide.time` 0 and 1.42-second (`0.71` normalized) comparison:
  overlapping gates make `always` and `legato` triggers bit-identical and
  1.42 seconds differ from zero; detached gates suppress travel for `legato`
  so 0 and 1.42 seconds are bit-identical, while `always` carries the previous
  pitch; sustain-deferred releases bridge the same overlap bit-identically;
  the serial and parallel routing matrices both preserve those trigger/gate
  relations while remaining render-distinct, positive macro7-to-`glide.time`
  travel opens glide from a zero host-backed base, and unity macro7 with depth
  -1 shadows the 1.42-second base back to the zero-glide render. Each case
  records exact lane-gate conversion and renders bit-identically to the shared
  Forge runtime;
- bitwise plugin-versus-shared-runtime parity for the initial factory case,
  every canonical factory preset across deterministic key/velocity/sample-rate
  matrix cases, the five historical control tuples in fresh instances, all
  seven live matrix destinations across three representative routing presets
  plus wheel/pressure/bend under sample-offset automation, dense 17-point,
  irregular-block and dense irregular 17/127/512-block cutoff automation,
  native silent-input idle wake after eight blocks,
  host project position,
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
  claimed across it. Rejected state and catalog-missing embedded oscillator
  recipes surface in the VST3 editor header while the last valid sound is
  preserved; the control/UI-only diagnostic clears after a successful valid
  state restore and never emits host parameter gestures;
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
