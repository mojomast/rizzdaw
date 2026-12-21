# RE-STEMS-36 — relocated stereo stem verification

Queue item RE-STEMS-36 (input O+N, destination Linux). Result: **PASS 7/7** —
`docs/handoff/check_relocated_stems.py`; reference hashes in
`docs/evidence/relocated-stems.json`.

Fixture: three whole-song aligned stereo stems (drums/bass/keys, 4s at
48 kHz, distinct phases), terminal second exactly silent.

Verified:

- exact relocation re-resolves hash-identically with zero findings
- channel swap detected by L/R cross-comparison against reference
- sample-rate mismatch detected from the stream header
- shifted start detected and measured exactly (exact-match lag search over
  ±64 frames; smallest-|lag| zero-error wins) — a 7-frame shift reports
  exactly 7
- terminal silence violation reported when shifting truncates the silent
  tail
