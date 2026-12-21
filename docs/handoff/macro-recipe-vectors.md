# RE-MACRO-41 — portable macro recipe vectors

Queue item RE-MACRO-41 (input O+E, destination Interface). Result:
**PASS 8/8** — `docs/handoff/check_macro_recipe_vectors.py`; vectors in
`docs/evidence/macro-recipe-vectors.json`.

Findings:

- eight distinct macro positions (0.0..1.0 by sevenths) survive expansion
  exactly
- absent vs explicit-zero macros are value-identical (macro default is 0)
  but explicit zeros survive serialization — hosts must not strip them
  when the distinction matters for diffing
- canonical via route accepted; disabled flag orthogonal to validation —
  disabled slots preserved in serialization but inactive
- seven malformed slot classes all fail closed: prefixed/nonexistent dest,
  nonexistent macro, depth above/below range, via depth out of range, via
  source unknown
- depth range inclusive at exactly ±1.0
