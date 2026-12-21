# RE-PRE-197 + RE-TOGGLE-202 — QA-AMBER-63 corrective baselines

**Toggle matched red/green CONFIRMED.**

- RED on `ee161cdf` (unchanged drum base): corrective test
  `stationary_toggle_commits_once_across_a_preview_frame` pasted test-only —
  fails: step stays 0 after one real-interleaving click (left 0, right 100).
  Independent RE regression `re_pre197_toggle_click_with_interleaved_frame_commits_once`
  (down → frame → up → frame) likewise red: step stays 0.
- GREEN on corrective `034819ea4d893290356d0459c687efeb18a50722`: drums::
  serial 7/7 including the same regression.

**Voice exact entry RED on `ee161cdf`**: Enter on focused
`forge-deep-glide.time` (Voice section, group 0) never mounts
`forge-entry-glide.time` — reproduces QA-AMBER-63 blocker 2 exactly. Awaiting
the consolidated Voice corrective for matched green.

**Notched horizontal roll**: baseline pending (next).
