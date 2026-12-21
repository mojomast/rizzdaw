# RE-TICKS-40 — odd-rate clip boundary exchange vectors

Queue item RE-TICKS-40 (input O+N, destination Linux). Result: **PASS 10/10**
— `docs/handoff/check_rate_boundary_exchange.py`; vectors in
`docs/evidence/rate-boundary-exchange.json`.

44.1/48 kHz conversion is exactly rational 160:147:

- multiples of 147 frames at 44.1k convert losslessly (exact integers at
  48k); exact positions round-trip identically
- adjacent clip boundary converts to an exact shared frame — half-open
  [start,end) invariant preserved
- odd positions are fractional; deterministic policy: start floors (onset
  never late), end ceils (content never truncated); one-frame loss
  inspected — worst case is sub-frame in both directions, never a whole
  frame of content
- silent preroll lossless when frame-aligned; odd preroll starts floor to
  early-or-exact
