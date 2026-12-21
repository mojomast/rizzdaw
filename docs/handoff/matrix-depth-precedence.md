# RE-DEPTH-106 — matrix.N.depth vs route[N].depth precedence

Queue item RE-DEPTH-106 at `0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f`
(task/forge-studio-playable). Result: **PASS 6/6 through the real
`forge_patch::RecipeBanks::bind` consumer** — no mirrors, no rewriting.
`docs/handoff/check_matrix_depth_precedence.py`; evidence
`docs/evidence/matrix-depth-precedence.json`; fixtures committed at
`docs/evidence/depth106-fixtures/`.

Located semantics (consumer-verified):

- **precedence: matrix.N.depth WINS over route[N].depth** — routes load
  first, then `set` scalars overwrite. route depth -0.8 + matrix.1.depth
  1.0 → engine depth exactly 1.0
- matrix depths are NORMALIZED wire values: matrix.1.depth 0.75 → signed
  0.5 (canonical 2x−1 conversion); route depths are already signed −1..1
- sparse slots 1/5/16 → engine slots 0/4/15 exactly (1-based wire), depths
  exact including negatives, no compaction
- matrix depth on a slot with no route: rejected with named error — never
  silently creates a route
- route depth outside −1..1: rejected with `route[i].depth` diagnostic

Scope note: the loader consumer is verified end-to-end; the
CLI→Studio→render chain and the serialization inverse are not exercised
in this check — flagged as remaining depth if wanted.
