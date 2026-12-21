# RE-CORRECT-203 — consolidated Voice + Notes corrective boundary

Pin `5a128ddf2aa436bf037018c85b5770fc7295f8fb` tree `7ed02e041371c7ded3f510a6e814cb77d4a04b8c` (verified exact).
**All green, no diagnostics — no compile errors, no focus mismatches:**

- studio voice 6/6, notes:: 28/28 (incl. new viewport_tests), drums:: 7/7,
  exact_entry 6/6 (incl. new voice_entry_tests), docked_editor 1/1
- lib live_mono_glide 1/1, live_glide_edit 1/1

**Matched red/green — Voice exact entry (QA-AMBER-63 blocker 2):** the
independent RE regression `re_pre197_voice_glide_time_exact_entry_mounts`
(Enter on focused `forge-deep-glide.time` must mount `forge-entry-glide.time`)
is RED on ee161cdf and GREEN unmodified at this pin. Combined with the
RE-TOGGLE-202 drum match, two of three QA-AMBER-63 blockers now have
independent matched red/green. Notched-roll red-paste verification follows.
