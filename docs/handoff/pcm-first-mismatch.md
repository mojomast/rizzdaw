# RE-HISTORY-27 — compact PCM first-mismatch analyzer

Queue item RE-HISTORY-27 (input O+F, destination QA + Plugin). Result:
**PASS 9/9** — `docs/handoff/check_pcm_first_mismatch.py`, machine report
`docs/evidence/pcm-first-mismatch.json`.

Analyzer contract for paired native PCM traces (bitwise f32 comparison):

- exact first-mismatch frame location
- **missing-first-samples**: mismatch at frame 0 with asymmetric nonzero
  content
- **signed-zero**: mismatch bits exclusively ±0.0 sign differences —
  numerically zero, bitwise distinct, benign but byte-visible (vacuous-truth
  guard: pure length mismatches never classify as signed-zero)
- **channel-swap**: candidate channels permuted — detected by comparing
  direct vs swapped divergence energy over a window
- **bounded-smoother**: divergence reconverges to bitwise equality for ≥64
  consecutive frames — span and reconvergence frame reported (filter state
  settling signature)
- **persistent-divergence**: no reconvergence within the trace
- length mismatch flagged distinctly

Validated on synthetic traces: exact match control, first-frames zeroed,
±0.0 injection, channel permutation, 40-frame bounded divergence,
permanent amplitude change, exact frame indexing, truncated trace.
