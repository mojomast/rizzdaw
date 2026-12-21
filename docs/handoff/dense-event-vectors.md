# RE-EVENTS-47 — dense chord vectors around the event limit

Queue item RE-EVENTS-47 (input O+P, destination QA). Result: **PASS 13/13**
— `docs/handoff/check_dense_event_vectors.py`; vectors in
`docs/evidence/dense-event-vectors.json`.

Canonical budget pins (pin P forge_live.rs): MAX_HOST_EVENTS 256,
MAX_POINTS 128 per independent control queue (sustain/bend/panic),
host panic consumes one host event, automation panic does not.

Findings:

- 128-note dense chord = exactly 256 events fills the budget, zero dropped
- 129 notes = 258 events: exactly 2 dropped — and they are the TAIL
  releases of the final notes, exposing a ringing-keys risk consumers
  must handle (dropped releases, not attacks)
- same-frame release-before-attack ordering verified independent of input
  order; repeated-key attacks carry independent host identity with the
  last release at its own frame
- pedal points queue independently (128-point control queues) without
  consuming the note budget; panic consumes exactly one host event
