# RE-SCORE-21 — offline score interchange oracle

Queue item RE-SCORE-21 (input Z+U, destination Integrator + Linux). Result:
**PASS 17/17** — `docs/handoff/check_score_interchange_oracle.py`, machine
report `docs/evidence/score-interchange-oracle.json`.

Canonical semantics pinned at pin U (`instrument.rs` + `forge_score.rs`):

- simultaneous off/on at one frame: edge ordering Step 0 < Off 1 < On 2 —
  release BEFORE attack; exact coincidence (off == start) reuses the lane,
  so neither a swallowed attack nor a stuck note occurs
- stable global sort by start before lane allocation
- `place()`: absolute = clip-start frames + (note − source offset), clamped
  to the clip interval; degenerate notes (start ≥ off) dropped
- ticks→frames must use the cumulative tempo map; the oracle demonstrates a
  constant-rate approximation misplaces a tied note across a 120→60 edge by
  thousands of frames — far beyond rounding

Classifier contract (distinguishes failure classes):

- `rounding`: identical note identities, all attack/release positions
  within ±1 frame
- `dropped-notes`: reference attack missing in candidate
- `duplicate-attacks`: two attacks on one lane without intervening release
  (proven by feeding the order-swapped mutation)
- `positional-divergence`: beyond-rounding displacement (proven by the
  constant-rate tempo-edge mutation)
- `match`: byte-identical positions

Validated positive/negative controls across simultaneous ordering, lane
reuse, tempo-edge ties, nonzero clip starts, clamping-vs-dropping and
rounding collapse. Offline; no host execution.
