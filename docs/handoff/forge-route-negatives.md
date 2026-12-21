# RE-ROUTES-20 — preset interchange negatives

Queue item RE-ROUTES-20 (input Z+F, destination Plugin). Result:
**PASS 29/29** — `docs/handoff/check_forge_route_negatives.py`, machine
report `docs/evidence/forge-route-negatives.json`.

Canonical loader diagnostics pinned at pin F (`crates/rizz-engine/src/forge_patch.rs` `bind()`):

- duplicate slot → `route[{i}].slot: duplicate` at the second occurrence
- depth outside −1..1 (incl. NaN) → `route[{i}].depth`
- missing/invalid via source (out-of-range ordinal, leading zero, unknown
  token, empty) → `route[{i}].via`
- invalid source / slot 0 / slot 17 / >16 entries → dedicated diagnostics
- `set matrix.N.depth` without an existing route slot → whole patch rejected
  as an inactive control
- routes validated before control application — deterministic diagnostic
  ordering

Unchanged active recipe: `bind()` is pure — it constructs a local `Patch`
and returns `Ok(p)` only on success; rejection yields only an error string,
so a rejected interchange input cannot disturb the host's active recipe.
Source shape pinned plus mirror-level no-partial-state verification.

Valid-source alphabet pinned: velocity/key/wheel/random/pressure/bend/
constant, env1–3, lfo1–4, macro1–8; ordinal parsing rejects 0, out-of-range
and leading-zero forms. Positive controls confirm boundaries (depth exactly
±1 accepted).
