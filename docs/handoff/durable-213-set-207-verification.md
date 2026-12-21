# RE-DURABLE-213 + RE-SET-207 at 74a13c755

**DURABLE-213** at `74a13c755a6e95f081a236416aa33fc260d8164b` tree
`0407c7e9a2db400595dd81b7e089853dbaa4d395` (exact) — all green, no diagnostics:
different_edits_retain_only 1/1, checkpoint_pins_old_beat 1/1,
clipboard_pins_previous 1/1.

**SET-207 PASS** — independent eleven-source stress (real controller, scratch):

- 11 nonempty synthetic live Forge sources at 112 BPM (plus one empty starter
  track, total 12): exactly **11** stems published — the empty track correctly
  produces none
- All 11 stems frame-aligned at exactly **12857 frames**, matching the exact
  112 BPM half-bar expectation (480 ticks) to the frame
- Zero silent stems (peaks up to 0.059); master same excerpt length, peak 0.432
- Exports never mutate the project snapshot (Arc::ptr_eq)
