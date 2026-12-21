# RE-PICKUP-59 — PPQ import rounding

Queue item RE-PICKUP-59 (input O+N, destination Linux). Result:
**PASS 10/10** — `docs/handoff/check_ppq_import_rounding.py`; conversion
tables in `docs/evidence/ppq-import-rounding.json`.

Findings:

- 480 PPQ imports losslessly (exact doubling); adjacent off/on boundaries
  survive conversion exactly
- 1000 PPQ is lossy at non-divisible ticks; rounding policy is
  consistent per input tick, so the same tick can never round differently
  in two notes — adjacency is never torn by rounding
- zero-length inputs enforce the 1-tick minimum; rounding-collapsed notes
  are rescued to nonzero duration
- terminal bar count flags partial trailing bars (3 full + dangling
  ticks) vs exact bar-aligned ends counting complete
