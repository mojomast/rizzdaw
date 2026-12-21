# RE-DELIVER-204 + RE-NOPORTAL-205 at 94df449fb

**DELIVER-204** at `94df449fb6a7b9cc7cab6cf77250a7041648c30b` tree
`c0be3fc98b7dc77e5b141cff43d8b52ebcf74b4e` (exact) — all green, no diagnostics:
studio output:: 5/5, rename_accepts 1/1, lib controller::export:: 9/9.

**NOPORTAL-205 PASS** — independent production export path on the real
Afterglow fixture (copied into scratch, no portal involved):

- Mix: peak 0.5967 over 96000 frames — non-silent actual PCM
- Stems: 4/4 published, every stem exactly 96000 frames (frame-aligned),
  zero silent stems
- No overwrite: repeat export publishes to a distinct uuid folder
  (`Rune Stems ef659dd0…` vs `Rune Stems e3e21247…`); first set byte-identical
  after the second export

Caveat: Afterglow carries 4 tracks, not 11 — if an 11-track fixture was
intended, realign; the alignment/no-overwrite/non-silence mechanics are
track-count-independent.
