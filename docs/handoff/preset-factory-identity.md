# RE-EDIT-62 — edited preset factory identity

Queue item RE-EDIT-62 (input O+P, destination Plugin). Result:
**PASS 8/8** — `docs/handoff/check_preset_factory_identity.py`; evidence
in `docs/evidence/preset-factory-identity.json`.

Findings:

- edited scalars are authoritative overrides; factory index/name is
  provenance only; untouched components inherit factory values
- restore uses the preset payload, never a recomputed factory table —
  evolved factory definitions cannot silently rewrite stored presets
- contradictory factory index does not alter restored values, but the
  contradiction is detectable by payload-vs-claimed-factory comparison
- out-of-range factory index is detectable at load
