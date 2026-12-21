# RE-CHAIN-71 — preset state independence

Queue item RE-CHAIN-71 (input O+P, destination Plugin). Result:
**PASS 6/6** — `docs/handoff/check_preset_state_independence.py`; evidence
in `docs/evidence/preset-state-independence.json`.

Findings:

- independent second load carries zero fields from the first preset:
  A's macro1/filter1.cutoff keys and both depth overrides absent from B
- B has exactly its own routing (slot 0 lfo1-via-env1 depth 0.9); A's
  slot 1 macro2 route does not exist
- adjacency symmetric: reloading A after B is byte-identical to the
  first A — load order never affects resulting state
