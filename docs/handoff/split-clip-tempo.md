# RE-SPLIT-60 — split clip under tempo change

Queue item RE-SPLIT-60 (input O+N, destination Integrator). Result:
**PASS 9/9** — `docs/handoff/check_split_clip_tempo.py`; evidence in
`docs/evidence/split-clip-tempo.json`.

Findings:

- split arithmetic exact: lengths sum to the original, join position
  exact, second-half source offset contiguous, outer fades survive while
  join edges are hard cuts
- tempo change (120→90) leaves ALL tick-domain geometry invariant; only
  the frame mapping rescales (join at 96000f@120 vs 128000f@90)
- source coverage continuity is a tick-domain invariant — immune to tempo
- round trip at the new tempo byte-exact; concatenated coverage identical
  to the unsplit reference — split is nondestructive
