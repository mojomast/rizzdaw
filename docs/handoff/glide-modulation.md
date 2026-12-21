# RE-GLIDE-30 — zero-base glide modulation vectors

Queue item RE-GLIDE-30 (input O+E, destination both hosts). Result:
**PASS 15/15** — `docs/handoff/check_glide_modulation.py`, vectors in
`docs/evidence/glide-modulation.json`.

Canonical pins from pin E: glide.time unit s Linear 0..2 default 0;
glide.trigger choice always/legato (structural, never a matrix destination);
matrix delta = source×depth×via accumulated in normalized units; taper
applied ONCE with clamp.

Consumer-loadable vectors:

- zero-base active: constant×+0.5 → exactly 1.0s; velocity 0.8×0.5 → 0.8s
- zero-base inverted: negative depth clamps at 0.0s — inverted modulation
  at zero base is inaudible BY DESIGN (normalized clamp saturates);
  nonzero-base inversion reduces exactly (1.0s base cancels to 0.0s)
- plain host units: evaluate returns seconds within [0,2], never normalized
  leakage; full-depth constant hits exactly 2.0s
- no double normalization: wire 0.75 → canonical +0.5 once (1.0s out);
  double conversion yields 0.0 — detectably wrong, oracle vector supplied
- trigger labels round-trip byte-exactly; glide.trigger cannot be routed
