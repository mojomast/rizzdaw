# RE-UNITS-23 — normalized/plain/display units oracle

Queue item RE-UNITS-23 (input O+H, destination both hosts). Result:
**PASS 19/19** — `docs/handoff/check_forge_units_oracle.py`, machine report
`docs/evidence/forge-units-oracle.json` with consumer-loadable vectors.

Canonical semantics mirrored from pin H (`params.rs` normalize/denormalize
with f32-epsilon endpoint snap; `control.rs` wire/readout/parse with comma
disambiguation and kHz/ms scaled units):

- octave edges: 10 exact doublings 20Hz–10.24kHz round-trip within 1e-9
  relative through normalized form
- rounding cutovers: display precision loss identified — e.g. ratio plain
  0.0005 displays as a 3-decimal string whose reparse is lossy by
  construction; exact display values survive
- ms cutover: sub-second values display in ms, others in s; reparse is
  precision-limited (50ms tolerance documented in vectors)
- kHz cutover: `1.000 kHz` reparses within display precision
- comma decimal: `0,625` parses as decimal comma; `20,000` on the Hz cutoff
  is genuinely ambiguous (20.0 Hz decimal-comma vs 20000 Hz grouped — both
  in range) and rejected with the canonical ambiguity error; `1,024` is
  unambiguous because decimal-comma 1.024 Hz is out of range, yielding
  grouped 1024 Hz; scaled unit `1,024k` bypasses grouping entirely
- wrong units (`ms` on Hz, `hz` on s) rejected; out-of-range rejected;
  endpoint type-in survives via the f32-epsilon snap
