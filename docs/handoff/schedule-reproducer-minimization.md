# RE-REPLAY-17 — regression reproducer minimization

Queue item RE-REPLAY-17 (input Z+A, destination QA+Linux). Result:
**PASS 18/18** — `docs/handoff/minimize_schedule_reproducer.py`, machine
report `docs/evidence/schedule-reproducer-minimization.json`.

Contract: given a failing lab comparison with divergence at frame D and
render tail T, `minimize(schedule, D, T)` produces a replayable prefix of
length D+T that:

- drops notes starting at/after the cut (they cannot influence the window)
- keeps every note that can influence the window with original note_id,
  pitch, velocity and tick provenance; notes crossing the boundary are
  closed exactly at the cut so the prefix is renderable
- keeps the pedal (sustain) event prefix so pedal state at the cut is
  exactly reconstructable
- keeps the transport entries before the cut so the active tempo at the cut
  is preserved
- trims automation lanes to the same cut; output is a well-formed schedule

Validation (synthetic per queue item; no host execution):

- dropped-off failure: mutation survives minimization — the minimized
  mutated reproducer still differs from the minimized reference at the same
  note with identical ID sets
- shifted failure: shifted note preserved with correct position and intact
  pitch/velocity identity
- structural invariants: ID preservation, boundary-close, pedal state and
  tempo context preservation, idempotence, monotonic shrink, input purity
- pin-A portable reference conformance: real 8-note 44.1kHz schedule
  minimizes correctly with provenance intact
