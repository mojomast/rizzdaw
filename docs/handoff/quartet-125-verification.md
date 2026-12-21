# RE-QUARTET-125 — four independent Forge instruments + automation boundary

Queue item at `4f9ccfa92ca69f6f0e7c0910af5c95319457a985`
(task/rune-live-integration), actual controller scratch test (branch
untouched). Result: **PASS with one verbatim save rejection at the
automation boundary.**

Passes: four independent forge instruments on four tracks, distinct
presets, distinct per-track `filter1.cutoff` scalars (0.1/0.3/0.5/0.7),
all exact through save/reopen — zero cross-instance leakage.

Automation boundary findings (verbatim, queue-requested):

1. `edit_rack_macro_lane(track, 0, …)` → `Select macro M1 through M8` —
   macro indices are 1-based, index 0 rejected.
2. Index 1 accepted — but the subsequent save fails:
   `Save failed at step 1 (serializing the project): Invalid or damaged
   project: Cannot safely save Forge on Audio 1`. A macro-automated forge
   track is unsaveable at this pin: the lane write flips the CR-014 save
   validation (`accepts_forge` false or non-canonical patch round-trip).

No rewriting; reproducer retained in the warm target scratch tree.
