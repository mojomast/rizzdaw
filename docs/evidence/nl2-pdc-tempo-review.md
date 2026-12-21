# NL2 PDC tempo · independent RE static review

Scope requested in PR #9 comment `7860214761`: the four-file
`ade89114..dfa23a75` engine delta on the Linux witness base `e0045cf3`.
K4 remains a test prototype. This is a source review only; I did not run a
new build or tests. The executed witness remains Linux's 27/27 run on
temporary tree `4280aaded62caab611d92de671bb2a14f10034a0`.

## Verdict

**No adoption-blocking correctness gap found in the reviewed scope.** The
delta correctly extends the existing position/tempo provenance mechanism to
ordinary built-in and plugin effect automation, and the tested inclusive
storage boundary matches independent budget arithmetic. No K5 plan conflict
found. Adoption can proceed on the existing witness evidence, subject to the
limitations below.

## Delayed-event tempo history

Reviewed `automation.rs`, `plan.rs` and `render.rs` at `dfa23a75`.

- Delayed positions now carry their stamped `TempoBpm` into the normal
  built-in and plugin automation paths, rather than only clocked effects.
- `Curve::value_on` uses the compiled sample table for current-tempo frames
  and re-evaluates original tick anchors through the reconstructed source
  `ConstantTempoMap` for in-flight frames. This avoids quantizing the
  playhead through a tempo conversion and preserves both step and linear
  interpolation anchors.
- `source_frames` reconstructs a map only when the stamped tempo changes.
  `ConstantTempoMap` is copy-only value state; construction performs exact
  scalar decomposition and does not allocate. Curve clock points are cloned
  during plan compilation, not in the audio callback.
- Macro playback already accepted a source map; the delta correctly passes
  that map through `Controls::apply` and marks macro-controlled plans as
  timed.
- The tests compare zero-delay reference output against delayed output after
  one or two tempo edits, across step/linear shapes, built-in/plugin targets,
  delays 4353/337 and block sizes 64/127/512/4096. Two edits within the
  longer delay exercise several stamped plan generations in one delay span.
- The previously documented first-entry limitation remains: frames acquired
  from an untimed predecessor have only the predecessor BPM, so earlier tempo
  edits inside that unstamped suffix cannot be reconstructed. That limitation
  was already explicit in `T-247-timing-review-linux.md`; this delta neither
  fixes nor worsens it.

No new audio-thread allocation, lock, I/O or panic path was identified in
the changed evaluation path.

## Inclusive delay budget

Independent static accounting for the test's single direct path:

- upstream automated lanes: latency device charge `2D` plus untimed position
  history `D` gives `3D`. At `D = 2,796,202`, total is `8,388,606`, and at
  `D + 1` total is `8,388,609`, straddling the `8,388,608`-stereo-frame cap.
- downstream automated lanes: latency device charge `2D` plus timed position
  history `2D` gives `4D`. At `D = 2,097,152`, total is exactly `8,388,608`,
  and at `D + 1` total is `8,388,612`.
- `reserve_delay` uses `checked_sub`, so exact equality is admitted and one
  frame beyond the integral boundary is rejected.

`git diff --check ade89114..dfa23a75` exited 0. Reference arithmetic:
`awk 'BEGIN{B=2^23; du=2796202; dd=2097152; print B,3*du,3*(du+1),4*dd,4*(dd+1)}'`
returned `8388608 8388606 8388609 8388608 8388612`.

Nonblocking observation: the macro-lane timed predicate does not itself
require a nonzero device arrival, unlike the curve predicate. That can be
memory-conservative for a macro-controlled device that is currently
undelayed. It is bounded by the same admission budget and does not create a
timing correctness defect, but a future refinement could charge macro-only
undelayed chains less conservatively and add a matching boundary probe.

## K5 plan conflict review

Reviewed the K5 integration present in `e0045cf3` and the packet/dispatch
contract. No conflict found.

- K5 transforms complete, untrimmed Studio patterns in local 960 PPQ ticks
  before tick-to-frame conversion, placement, voice allocation and chase.
  It is compile-time note-list transformation and is not computed on the
  audio thread.
- The reviewed PDC delta affects downstream effect parameter automation and
  macro evaluation for audio already inside compensated device chains. It
  does not alter note transformation, score placement, voice allocation,
  chase, Forge print inputs, or the instrument edge path.
- Instruments still render from the transport `positions` at the instrument
  edge; downstream effect latency does not require K5 notes to be
  re-transformed with delayed tempo provenance.
- K5 consumes the separate instrument-note budget and owns
  `crates/rizz-engine/src/midi_fx/`; the PDC delta touches neither that
  directory nor the note budget. The shared `plan.rs` integration applied
  cleanly in the witness tree.
- No direct combined K5 × delayed-effect automation test exists. Static
  review found the paths orthogonal, so this is coverage information rather
  than a blocking conflict.

## Limits

No new Cargo build, test run, platform gate, physical MIDI/audio endpoint,
or Windows validation was performed, consistent with the owner's
no-new-build instruction absent a blocking gap. K4 was not reviewed beyond
confirming that the PDC delta does not change its test-prototype status.
No contract or dependency change is requested. I did not access forbidden
sources (SPEC §0.2).
