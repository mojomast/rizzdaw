# RE-PARTS-50 — Lantern recipes through consumer schemas

Queue item RE-PARTS-50 (input O+A, destination both hosts). Result:
**PASS 10/10** — `docs/handoff/check_lantern_recipe_schemas.py`; inventory
in `docs/evidence/lantern-recipe-schemas.json`.

All seven generated Lantern recipes (Arcwire, Beacon, Brush, Fleck, Haze,
Keel, Thump) validate clean through the consumer schema mirror: zero
missing tables, zero invalid routes. Every referenced table (Quiet Nave,
Night Gravel, White Rapids, Wire Chime, Felt Tooth, Velvet Mouth) exists in
the canonical recipes::ALL inventory.

Controls verified:

- unknown table flagged; lower-cased table name rejected — the contract is
  exact case-sensitive matching (per recipes.rs)
- invalid route destination (osc3.pos) flagged; duplicate slot flagged
- no unsupported defaults found in any recipe
