# RE-VOICE-49 — voice state round trip

Queue item RE-VOICE-49 (input O+P, destination Plugin). Result:
**PASS 10/10** — `docs/handoff/check_voice_state_roundtrip.py`; fixtures in
`docs/evidence/voice-state-roundtrip.json`.

Canonical pins (pin P catalog): mode [poly,mono,legato] default poly;
polyphony Integer 1..32 default 32; glide.trigger [always,legato];
glide.type [time,rate].

Findings:

- preset and session voice fixtures (non-default mode/polyphony/
  glide.trigger/glide.type) round trip byte-exactly through structural
  replacement
- scalar precedence: explicit serialized state overrides catalog defaults;
  absent keys fall back to defaults independently
- six invalid controls all rejected: unknown enum labels for each select,
  polyphony below floor/above ceiling/non-integer
- boundaries inclusive: polyphony 1 and 32 valid
