# Forge external parameter identity mapping

Status: frozen as the adapter identity contract used by the owner-approved
host-neutral runtime extraction. VST3 IDs are immutable compatibility IDs. The
CLAP column remains a proposed reuse of the same numeric values until the CLAP
adapter's format-specific flags and event semantics are separately approved.

## Identity rules

- Canonical semantic keys come from `rizz-dsp` descriptors or explicitly named
  adapter performance/action controls.
- Dense adapter indices are implementation details and must never be exposed as
  host parameter IDs.
- Existing VST3 IDs are append-only and immutable. Retired controls become
  tombstones; their IDs are never reused. The VST3 controller exposes
  `IRemapParamID` same-class identity mappings for every current stable ID so
  compatible host-side replacement can retain automation IDs; foreign class IDs
  and unknown IDs have no mapping.
- CLAP proposes to reuse the same numeric `u32` values only as a convenience.
  Numeric equality does not make flags, interpolation, note-expression or
  program semantics identical across formats.
- New host parameters are appended after owner review; no parameter is added
  merely because a dense implementation index is convenient.

## Current external parameters

| Canonical key | Meaning | VST3 ID | Proposed CLAP ID | Current value/event semantics |
|---|---:|---:|---:|---|
| `filter1.cutoff` | live matrix destination | `0x46470001` | `0x46470001` | normalized host value denormalized through canonical logarithmic descriptor |
| `filter2.cutoff` | live matrix destination | `0x46470002` | `0x46470002` | same as above; audible only when the patch enables filter 2 |
| `osc1.pos` | live matrix destination | `0x46470003` | `0x46470003` | normalized host value denormalized through canonical linear ratio descriptor |
| `osc2.pos` | live matrix destination | `0x46470004` | `0x46470004` | same ratio semantics |
| `osc1.level` | live matrix destination | `0x46470005` | `0x46470005` | same ratio semantics |
| `osc2.level` | live matrix destination | `0x46470006` | `0x46470006` | same ratio semantics |
| `glide.time` | live matrix destination | `0x46470007` | `0x46470007` | normalized host value denormalized through canonical seconds descriptor |
| `performance.wheel` | global modulation-wheel input | `0x46470101` | `0x46470101` | normalized 0…1 performance source |
| `performance.pressure` | global channel-pressure input | `0x46470102` | `0x46470102` | normalized 0…1 performance source |
| `performance.bend` | global pitch-bend input | `0x46470103` | `0x46470103` | normalized 0…1 host value mapped to bipolar -1…1 shared performance input |
| `performance.sustain` | sustain pedal level | `0x46470104` | `0x46470104` | thresholded sustain; nonautomatable in VST3 |
| `performance.all_notes_off` | momentary normal release action | `0x46470105` | `0x46470105` | every explicit point is a trigger; nonautomatable in VST3 |
| `performance.all_sound_off` | momentary panic/hard-retirement action | `0x46470106` | `0x46470106` | every explicit point is a trigger; nonautomatable in VST3 |
| `programs.factory` | immutable factory preset selector | `0x46470107` | `0x46470107` | stepped list/program selector; VST3 `kCanAutomate` is withdrawn under Option A, with structural prepared replacement neither continuous nor sample-accurate automation |

## CLAP proposed plain values and flags

Status: freeze candidate for owner/integrator review, not implemented behavior.
CLAP parameter values are plain `f64` values, not VST3 normalized positions.
The proposed v1 mapping below uses canonical units at the format boundary and
converts them into the shared runtime's normalized positions inside the thin
adapter. Numeric ID reuse does not make value ranges or interpolation
identical.

| Canonical key | Proposed CLAP plain min/default/max | Proposed flags | Boundary conversion |
|---|---:|---|---|
| `filter1.cutoff` | 20 / 1000 / 20000 Hz | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | canonical logarithmic `Descriptor::normalize` |
| `filter2.cutoff` | 20 / 1000 / 20000 Hz | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | same as above |
| `osc1.pos` | 0 / 0 / 1 ratio | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | identity ratio |
| `osc2.pos` | 0 / 0 / 1 ratio | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | identity ratio |
| `osc1.level` | 0 / 0.5 / 1 ratio | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | identity ratio |
| `osc2.level` | 0 / 0 / 1 ratio | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | identity ratio |
| `glide.time` | 0 / 0 / 2 s | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | canonical linear `Descriptor::normalize` |
| `performance.wheel` | 0 / 0 / 1 | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | identity global wheel |
| `performance.pressure` | 0 / 0 / 1 | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | identity global pressure |
| `performance.bend` | -1 / 0 / 1 bipolar performance units | `IS_AUTOMATABLE \| REQUIRES_PROCESS` | `(plain + 1) / 2` into the shared normalized 0..1 bank position |
| `performance.sustain` | 0 / 0 / 1 | `IS_STEPPED \| REQUIRES_PROCESS` | stepped sustain level, active when the converted value is at least 0.5; no automation flag |
| `performance.all_notes_off` | 0 / 0 / 1 | recommended omitted in v1; fallback `IS_STEPPED \| REQUIRES_PROCESS` | if exposed, every accepted event is a trigger independent of payload, matching the shared momentary contract |
| `performance.all_sound_off` | 0 / 0 / 1 | recommended omitted in v1; fallback `IS_STEPPED \| REQUIRES_PROCESS` | if exposed, every accepted event is a trigger independent of payload, matching the shared momentary contract |
| `programs.factory` | 0 / 0 / 127 factory index | `IS_STEPPED \| IS_ENUM \| REQUIRES_PROCESS` | integer index converted with `normalized_program(index)`; no automation flag |

Unless a row explicitly says otherwise, the proposed v1 flags omit
`IS_MODULATABLE*`, every per-port/channel/key/note-ID automation or
modulation bit, `IS_PERIODIC`, `IS_READONLY`, `IS_HIDDEN` and `IS_BYPASS`.
`IS_ENUM` for factory programs requires text for every immutable factory name.
The adapter must validate/truncate stepped input exactly according to the CLAP
stepped-value contract rather than rounding normalized VST3 positions.
Finite continuous input is clamped to the published plain range before
conversion; non-finite input falls back to the parameter default, matching the
shared runtime's deterministic invalid-value behavior. Lifecycle rows remain
reserved stable identities even when the recommended v1 surface omits them.

Internal MIDI1 performance mapping is separate from host parameter automation.
If it emits parameter feedback for wheel, pressure, bend or sustain, the output
event must carry `DONT_RECORD` and preserve input liveness through `IS_LIVE` so
hosts do not double-record MIDI and parameter automation. Lifecycle triggers do
not emit persistent value feedback.

## VST3 queue interpolation to preserve

The current VST3 adapter treats ordinary parameter queues as piecewise-linear
automation. For a frame between two queue points it interpolates linearly in
normalized host space; a point exactly at the current frame becomes the segment
start. If several valid points share an offset, queue order is preserved while
consuming them, so the last consumed same-offset point is the effective segment
start. The value before the first point is the generation's captured parameter
bank value. Queued final values are written back only to the render generation
that captured them; unqueued parameters have no writeback store.

Program changes are explicitly outside this interpolation contract: the VST3
program selector remains a stepped list but is not exposed as host-automatable
under Option A. If a host nevertheless emits the stable ID in processor input,
every queued value is compatibility-tolerant structural replacement prepared
off the audio callback. Replacement is eventual and block-boundary ordered
rather than continuous or sample accurate, and no deterministic offline-render
program-automation timing is promised.

## CLAP discrete-event boundary

CLAP parameter input events are discrete sample-offset values. A CLAP adapter
must not claim bit parity merely by forwarding the same numeric events if the
host meaning differs from VST3 piecewise-linear queues. Before implementation,
golden traces must decide and freeze for each control whether the adapter:

1. treats every CLAP event as a step at its sample offset;
2. reconstructs an explicit ramp only when the host/protocol supplies one; or
3. uses another owner-approved interpolation contract.

That decision is format-specific and must not mutate the canonical Forge DSP
or descriptor smoothing. The shared runtime boundary should receive an explicit
block-control representation that records which interpolation contract the host
adapter applied.

## Notes and retirement

- Positive known note IDs must route only to their matching lanes; positive
  unknown IDs must not fall back to a current same-key lane.
- Wildcard/negative note-ID behavior must be characterized separately before
  extraction rather than inferred from one host.
- Lane stealing/choke is adapter-controlled voice retirement and must be traced
  distinctly from sustain release.
- CLAP `NOTE_END` is plugin-to-host retirement notification. It is not host
  sustain input and must not be used as a substitute for sustain semantics.
- All-notes-off is normal release; all-sound-off/panic is hard retirement.

## Transport and musical time

External adapters reuse `ForgeNode` and the original 960-PPQ musical tick
contract. Host transport flags, in-block changes, loopbacks and seeks are
characterized separately. Neither adapter may invent a second musical clock or
reinterpret routing boundaries while the Linux-owned shared-clock contract is
under review.
