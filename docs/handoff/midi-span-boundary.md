# RE-SPAN-67 — 64-bar span boundary

Queue item RE-SPAN-67 (input O+N, destination QA). Result: **PASS 7/7**
— `docs/handoff/check_midi_span_boundary.py`; evidence in
`docs/evidence/midi-span-boundary.json`.

Findings:

- phrase ending exactly on the 64-bar bound (245760 ticks at 960 PPQ)
  accepted; one tick past rejected with a named error
- note end is exclusive: off == bound is inside, last sounding tick is
  bound−1; notes starting at the bound are rejected (no room)
- validation never mutates: rejected and accepted drafts both intact
