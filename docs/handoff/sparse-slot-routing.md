# Sparse-slot routing follow-up (owner-directed)

Follow-up to RE-LIFT-66 per owner comment 7869976609, exercising the same
real-loader harness (no repeat build). Result: **PASS 8/8** —
`docs/handoff/check_sparse_slot_routing.py`; evidence with raw harness
output in `docs/evidence/sparse-slot-routing.json`.

Findings (real loader at Plugin pin 22bf75838):

- wire route slots are 1-based: file slot 1 → engine slot 0, file slot
  16 → engine 15. Slot 0 invalid; slot 17 rejected; duplicates rejected
  with named `route[i].slot: duplicate` error
- **correction to the RE-LIFT-66 observation**: there is no compaction —
  prism's slots 1,2,3 recall as 0,1,2 purely through the 1-based→0-based
  conversion. Sparse positions survive exactly: file slots 1+16 recall at
  engine slots 0+15, with via and depth overrides (including negative)
  byte-exact at the sparse positions.
