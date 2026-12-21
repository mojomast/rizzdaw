# RE-KIT-165 — multi-track drum bounce with repeated variations

Pin `22c93038f259896e3110189e815e0c7b64fa8b74` (input T exact).
Actual-controller scratch test (branch untouched). **PASS.**

- Two drum tracks + two chained variations: **fresh distinct media** for every
  clip (4/4 pairwise distinct MediaIds) — each bounce renders new media.
- **Exact geometry**: every clip exactly 3840 ticks (1 bar), consecutive
  positions 0/3840/7680.
- **Saved seeds**: variation seeds 1, 2 incrementing; seed survives save/reopen.
- **No key bleed**: distinct edits to variation 2 leave beat and variation 1
  media channel PCM **bitwise unchanged**.
- **Independent reopen edit**: after save_copy/reopen, further edits to v2
  leave beat media bitwise unchanged.
