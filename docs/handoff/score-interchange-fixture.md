# RE-SCORE-34 — portable score interchange fixture

Queue item RE-SCORE-34 (input O+Q, destination QA). Result: **PASS 10/10** —
`docs/handoff/check_score_interchange_fixture.py`; machine-readable fixture
with expected lane assignment in `docs/evidence/score-interchange-fixture.json`.

Fixture (960 PPQ, 8 notes):

- staggered chord: C/E/G/C starts 12 ticks apart, common release at 960 —
  verified occupying 4 distinct lanes
- same-key adjacent pair sharing exact boundary at 1440 — lane reuse by
  exact off==on coincidence, with release-before-attack edge ordering at
  the shared frame
- same-key overlap pair — forced onto distinct lanes

Conversion invariants: 960→480 PPQ rescale exact for every tick; lane
assignment and release-before-attack ordering identical after conversion;
all fixture ticks exact integers.
