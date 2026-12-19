# RE-ADSR-33 — envelope interchange oracle

Queue item RE-ADSR-33 (input O+I, destination both hosts). Result:
**PASS 12/12** — `docs/handoff/check_envelope_interchange.py`; vectors and
unrepresentable report in `docs/evidence/envelope-interchange.json`.

Canonical pins: identical envelope family for env1/2/3 — attack Linear
0..10s, decay/release Log 1ms..20s, sustain ratio, curves % −100..100,
retrigger choice restart/legato/reset-to-zero.

Findings:

- seconds round trips lossless within 1e-9 relative across all three
  envelopes at boundaries and defaults; Log endpoints exact (1ms/20s);
  zero attack exact
- non-default curve shapes (−100, −33.5, 66.7, +100) round trip exactly
- 9 retrigger label placements round trip byte-exactly
- unrepresentable values all rejected: negative seconds, above-ceiling
  times, below-floor decay, non-finite, out-of-range curves, unknown
  retrigger labels
