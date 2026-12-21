# RE-REMAP-70 — relocation collision behavior

Queue item RE-REMAP-70 (input O+N, destination QA). Result: **PASS 6/6**
— `docs/handoff/check_relocation_collision.py`; evidence in
`docs/evidence/relocation-collision.json`.

Findings:

- valid relative file wins even with a stale absolute fallback present;
  fallback absence is never fatal
- absolute fallback resolves when the relative candidate is genuinely
  missing
- same-name different-content collision is REFUSED — neither the wrong
  relative nor the valid absolute silently wins; the diagnosis names both
  the collision and the valid location
- corruption without any valid fallback is diagnosed distinctly
