# RE-PHASE-72 — LFO origin free/sync round trip

Queue item RE-PHASE-72 (input O+V, destination Interface). Result:
**PASS 8/8** — `docs/handoff/check_lfo_origin_roundtrip.py`; evidence in
`docs/evidence/lfo-origin-roundtrip.json`.

Findings:

- note-reset free LFO and transport-origin sync LFO both round trip
  byte-exactly; free→sync→free switching is lossless
- invalid origin/shape enums rejected with named errors
- shared/local consistency: `global` shares TRANSPORT phase per the
  pinned catalog text — global+free-origin is contradictory (nothing to
  share) and is flagged; global+transport is the coherent pairing
