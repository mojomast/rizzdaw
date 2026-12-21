# CR-draft: deterministic Forge factory-program replacement (Option B)

Status: design proposal for integrator/owner review. This is not approval to
restore factory-program `kCanAutomate`, not an implementation commit, and not a
request to change Forge DSP output. Option A remains the release contract until
every gate here is implemented, measured and independently validated.

## Problem

Factory-program replacement is structural. The current Option A adapter prepares
a replacement generation on a control worker and applies it at an audio block
boundary. That is correct for manual selection and state restore, but it is not
sample-accurate host automation and cannot make a deterministic offline-render
promise.

Owner-directed Option B is therefore a canonical runtime design problem, not a
VST3-local workaround:

- host automation may jump directly between arbitrary factory programs;
- the target program can change at any sample offset in a block;
- preparation cannot be started after the audio callback has already reached
  that sample;
- the audio callback must not allocate, deallocate, block, lock, perform I/O,
  log, panic or do unbounded work;
- output must remain bit-identical to the canonical Forge instrument for the
  documented program-transition semantics.

## Measurements already constraining the design

The owner-relayed measurements are comparison costs, not accepted budgets:

- prebuilding all 128 factory generations: about 309 ms CPU and +323 MiB RSS
  for one instance at 48 kHz/1024 frames;
- warming all 48 factory wavetable recipe banks: about 192 ms and +153 MiB RSS;
- preparing a generation after its recipe banks are warm: about 0.07 ms;
- a bounded current/neighbor generation cache is about 1.3 MiB per generation
  after shared tables, but cannot guarantee arbitrary automation jumps.

A scratch release-mode probe of the current table representations on this Linux
VM (`Basic`, one million direct carrier reads per representation) additionally
measured:

| representation | exact output | build time for `Basic` | immutable storage | direct read |
| --- | --- | ---: | ---: | ---: |
| precomputed cubic rows | yes | 3.596816 ms | 3,244,032 B | 28.376 ns/read |
| source mip samples | yes | 1.430189 ms | 811,008 B | 38.579 ns/read |

The two representations are already required to be bit-identical by the
existing polynomial/four-tap parity tests. The sample representation uses
4.0x less memory and builds about 2.5x faster for this probe, while direct
reads cost about +10.203 ns (+36.0%). End-to-end synthesizer cost is smaller
than that isolated read ratio and must be measured rather than inferred.

The same scratch probe built all 48 revision-1 recipe banks in release mode:
precomputed rows required 88.596754 ms and exactly 155,713,536 B (148.5 MiB);
mip samples required 53.376444 ms and exactly 38,928,384 B (37.125 MiB). The
payload sizes are the exact current shape (48 x 9 morph frames x 11 mip levels
x 2048 samples x 4 bytes for samples, and four coefficients per sample for
rows). The polynomial memory is consistent with the measured +153 MiB warming
cost once allocator/metadata overhead is included.

A second scratch experiment forced every production `TableBank::build` call to
use the sample representation and reran the release parity harness. All
196/196 audio comparisons remained bit-exact. Across the 32 measured factory
preset/polyphony rows, sample-representation process time was 1.001x-1.098x
the current polynomial baseline; most rows were 1.04x-1.06x, with the worst
measured 32-voice row at 1.098x. This is one-VM lower-bound evidence, not a
realtime guarantee, but it shows that the isolated +36% table-read cost does
not translate linearly into total synthesizer cost.

The release parity harness also records measurement-only startup rows for
four actual VST3 instances at 48 kHz/256 frames. On this Linux VM run the first
measured instance required 5.349827 ms create+setup and coincided with a gross
+5.805 MiB process RSS delta; the next three independent instances required
5.029219 ms, 4.993355 ms and 5.093876 ms and coincided with gross deltas of
about +4.31 MiB each. These rows include allocator, worker-thread and
test-process noise and are not exact artifact sizes. They are still important
baseline evidence: the current adapter has independent per-instance recipe
banks and no process-shared factory artifact catalog, so the
additional-instance rows are not warm shared-catalog evidence even though
their setup latency is already near the proposed 5 ms target.

The parity harness also records `callback_allocation_measurements` for note
traffic with scalar automation, factory-program compatibility queue input,
sustain/panic action parameters, zero-frame parameter flushes and a
4096-frame render. Each row counts same-thread allocator calls inside one
actual VST3 `process` callback after setup/input construction and before
teardown; the expected count is zero. These rows characterize the current
adapter only. They do not evidence the future shell reset, transition
segmentation or deterministic program-automation paths, which must gain their
own allocation-counter rows if Option B is implemented.

The release harness additionally records repeated offline-export rows for the
representative factory-preset set. Each row renders one second of eight-voice
audio through the actual VST3 ABI in offline mode, rewinds the supplied host
transport to zero and repeats the render four times in one instance with a
processing-state reset between repeats. Cold-first and warm repeat wall times,
realtime-speed factors and output fingerprints are machine-readable. File
writing, host project management and target-machine realtime guarantees are
outside the measurement. These rows characterize repeated rendering cost in the
current adapter; they do not evidence the future shell-reset or deterministic
program-transition paths, which must gain comparable repeated-export rows if
Option B is implemented.

`factory_program_preparation_measurements` now records cold and warm complete
factory-catalog control-thread selection passes through the actual VST3
controller path. In the first Linux implementation run, the forward cold pass
over all 128 programs cost 197.594 ms total (mean 1.544 ms/program) and
coincided with a gross +145.66 MiB process RSS delta; the reverse warm pass in
the same instance cost 10.504 ms total (mean 0.082 ms/program) with no observed
gross RSS delta. These are one-VM measurements including allocator and process
noise, not accepted budgets or latency guarantees. They independently reproduce
the design constraint above: recipe-bank warming dominates current preparation
cost and memory, while warm per-instance generation preparation is already
substantially cheaper. They do not evidence process-shared artifacts, audio
thread safety of any future transition, or deterministic program automation.

## Selected design direction

Use immutable shared factory artifacts plus reusable preallocated mutable voice
state. Do not prebuild 128 complete per-instance generations and do not copy
recipe tables per instance.

### 1. Immutable process-shared factory artifacts

Add an integrator-owned host-neutral catalog, conceptually
`ForgeFactoryArtifacts`, in the shared runtime or canonical engine layer:

- bind the 128 immutable factory programs once through the canonical patch
  binder;
- resolve the exact 48 revision-1 recipe identities through the canonical
  recipe catalog;
- store compiled patch/topology/automation metadata separately from mutable
  voice state;
- store mip tables in the memory-efficient exact sample representation by
  default;
- share immutable artifacts across plugin instances in the process behind
  integrator-approved ownership/lifetime rules.

This catalog is still original canonical Forge data generated from our own
recipes. It is not a blob copied into the plugin and does not add a desktop or
RizzDAW-application dependency.

### 2. Exact-output adaptive table promotion

Treat polynomial rows strictly as a performance cache, never as a semantic
representation:

- the exact sample representation remains available for every recipe;
- a control/setup worker may promote active or predicted recipes to polynomial
  rows;
- audio never waits for promotion; if promotion is absent or evicted, it reads
  the exact sample representation;
- because both representations are bit-identical, promotion, demotion, cache
  eviction and instance timing must not change PCM;
- use a bounded process-wide promotion cache. Initial proposed bound for
  measurement is 8 promoted recipe banks: 37.125 MiB immutable sample backing
  plus at most 24.75 MiB polynomial rows, before small patch metadata and
  allocator overhead. This is a proposed measurement budget, not yet an
  accepted release budget.

The cache replacement policy must be deterministic in its externally visible
audio result because representation is bit-exact. Wall-clock performance may
differ; PCM must not.

### 3. Reusable preallocated mutable voice shell

Split the live node conceptually into immutable compiled program data and
mutable voice/render state:

- allocate the voice shell during setup/state initialization, not in the audio
  callback;
- reuse the shell across factory-program replacements;
- define initial Option B transition semantics as a hard program cut: sounding
  voices from the outgoing program stop at the transition sample, mutable
  voice/envelope/filter/lane state is reset in bounded constant time, and the
  new program starts with no carried voices;
- copy the factory program's small normalized parameter bank into preallocated
  atomics at the same logical transition; no heap allocation or JSON parsing is
  involved;
- keep custom/self-contained patch replacement on the existing control-worker
  generation path. Option B covers immutable factory programs only unless a
  later owner decision expands it.

One shell is sufficient for hard-cut semantics because the block is segmented:
the outgoing program renders its final segment first, the shell is reset at the
exact boundary, then the new program renders the remainder. Crossfading or
overlap would require a second shell and is explicitly out of the initial
contract.

### 4. Deterministic same-sample ordering

Host event ordering across different VST3 parameter queues is not a semantic
contract Forge may depend on. Define canonical adapter ordering explicitly:

1. at a sample containing one or more factory-program points, only the last
   program point at that sample selects the program;
2. the selected factory program becomes active before note and scalar control
   events at that same sample;
3. scalar automation strictly before the transition sample belongs to the
   outgoing program; scalar automation at or after it belongs to the new
   program;
4. automation writeback is attributed to the generation active for that sample;
5. duplicate/same-sample ordering is fixed by these rules and does not depend
   on host queue iteration order.

This ordering is a contract decision requiring owner approval. It avoids
pretending that VST3 gives cross-queue sample ordering that it does not.

### 5. Bounded block segmentation

The shared runtime should scan the already bounded host input once at block
start and build fixed-capacity program-transition segments without allocation:

- process the active immutable artifact up to the first transition sample;
- reset/rebind the reusable shell in bounded constant time;
- continue with the new artifact;
- repeat up to a small fixed switch capacity per block, proposed initially as
  four for measurement;
- coalesce repeated transitions to the same program only when the documented
  ordering rules make that exactly equivalent;
- transitions beyond capacity increment a deterministic drop counter and are
  not applied. This is a documented capacity limitation, not silent loss; the
  exact capacity and whether it is acceptable require owner approval.

The scan/segment storage is fixed-size and preallocated. There is no recursion,
heap growth or waiting for worker preparation in the audio callback.

## Proposed measurement budgets

These are acceptance gates to validate the design, not claims already met.

### Memory

- immutable recipe backing for all factory tables: at most 40 MiB process-wide
  (the exact sample-storage theoretical payload is 37.125 MiB);
- polynomial promotion cache: initially capped at 8 recipes and measured end to
  end including allocator overhead;
- total process-shared factory artifact memory: target at most 64 MiB and hard
  release ceiling to be decided by the owner after measuring metadata overhead;
- mutable reusable voice shell: target no more than the current post-table
  generation cost (about 1.3 MiB) per instance, with no linear growth per
  factory program or per program automation point;
- no per-instance duplication of immutable recipe banks.

### Cold/warm latency

- first-instance cold immutable catalog preparation: target at most 75 ms CPU
  single-threaded at 48 kHz on the validation VM, based on the measured
  53.376444 ms for all 48 sample-representation recipe banks in the scratch
  release probe, before patch metadata/allocator overhead;
- additional instances after process-shared artifacts are warm: target at most
  5 ms plus reusable shell allocation;
- promotion of one recipe: measured separately and never required for correct
  PCM;
- setup/reset must never occur in the audio callback.

### Audio callback

- zero heap allocation/deallocation, blocking locks, filesystem/network access,
  logging, panics or unbounded scans;
- fixed maximum transitions per block; proposed initial measurement capacity 4;
- shell reset/rebind cost measured at 44.1, 48, 88.2, 96 and 192 kHz and at
  64/256/1024/4096-frame blocks;
- no xrun or realtime-overrun regression may be introduced into the existing
  performance baseline; any cold sample-representation CPU cost must be
  reported separately from warm promoted cost.

### Determinism and repeated export

For a fixed host event stream:

- repeated offline exports are bit-identical;
- output is invariant across block sizes when transition sample offsets are
  invariant;
- promotion cache state, prior program history, instance creation order and
  repeated export count do not change PCM;
- scalar automation before/after transition follows the approved ordering rule
  bit-exactly;
- canonical factory direct selection, session restore and manual selection keep
  their current behavior except for the documented transition semantics.

## Required validation before `kCanAutomate` can return

Implementation is not sufficient. Restoration of the flag requires all of:

1. canonical bit-exactness tests proving sample and polynomial table reads are
   identical across phases, morph positions, mip transitions and fractional
   rates;
2. allocation-counter proof for note traffic, scalar automation, program
   automation, shell reset, block segmentation, panic/sustain and large blocks;
3. golden traces for same-sample program/scalar/note ordering, duplicate
   program points, arbitrary jumps, transition-capacity overflow and stale
   writeback;
4. offline PCM matrices repeated across representative factory presets,
   including direct jumps, dense stepped program automation, block-size
   variation, repeated export and cold/unpromoted versus warm/promoted cache
   states;
5. memory and cold/warm latency measurements recorded in the machine-readable
   parity report;
6. actual host evidence in REAPER plus Steinberg/pluginval/Carla where
   available, and Windows validation of the exact head;
7. explicit owner acceptance of transition capacity, hard-cut semantics,
   same-sample ordering and the final memory/CPU budgets.

Until then the factory-program parameter remains nonautomatable under Option A.
Old saved host lanes remain compatibility input at best; Option B must not be
marketed as retroactively repairing them.

## Implementation breakdown if approved

1. Add characterization-only measurements for full-catalog sample/polynomial
   memory and end-to-end CPU cost; do not change production behavior.
2. CR the immutable factory artifact/mutable voice-state split in the shared
   engine/runtime, including ownership, thread lifetime and sample-rate rules.
3. Introduce exact sample-representation access with a bounded promotion cache
   behind integrator-approved canonical APIs.
4. Refactor live factory rendering around reusable preallocated voice shells
   without changing current manual/session replacement output.
5. Add fixed-capacity block segmentation and deterministic ordering using the
   shared host-neutral runtime.
6. Validate VST3 bitwise parity before exposing the flag; only then make the
   one-line host flag restoration and host-compatibility matrix update.
7. Reuse the same shared runtime contract for future CLAP rather than copying
   segmentation, cache or shell logic.

## Open owner/integrator decisions

- final process-wide memory ceiling and polynomial promotion capacity;
- acceptable cold first-instance setup budget and whether shared catalog
  preparation may use bounded worker parallelism;
- initial transition capacity per block;
- confirmation of hard-cut rather than crossfade transition semantics;
- confirmation that same-sample program-first ordering is the canonical
  contract;
- whether custom self-contained patches remain control-worker eventual
  replacements or need a separate deterministic design;
- whether the measured 1.001x-1.098x sample-representation process-time cost is
  acceptable as the simpler always-sample design, or whether the adaptive
  promotion cache is required to preserve the current performance envelope.
