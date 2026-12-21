# RE-ROLL-75 — four-part editing fixture

Queue item RE-ROLL-75 (input O+N, destination QA). Result: **PASS 11/11**
— generator `docs/handoff/build_editing_fixture.py` (deterministic),
checker `docs/handoff/check_editing_fixture.py`; fixture artifact at
`docs/evidence/editing-fixture.json` (309 notes), evidence in
`docs/evidence/editing-fixture-check.json`.

Fixture: 16 bars, 120 BPM, PPQ 960. Drums (kick/snare/hats with velocity
accents), bass (D C Bb A roots with phrase-end cross-bar overlaps), chord
triads Dm/C/Bb/A sustained with cross-bar overlap, lead entering at bar 9.
FX blocks on three tracks; stepped automation on lead cutoff.

Verification:

- structure, chord identity, cross-bar counts, velocity variation,
  late lead entry all confirmed
- original and edited copies reopen independently: edited lineage (lead
  octave, automation value, deleted drum bar) byte-exact; original
  byte-identical — divergent lineages distinguishable after reopen
- verification scope declared: model-level document mirror; no runtime
  consumer execution claimed in this artifact (actual-consumer
  verification remains the separately-pinned real-loader work)
