# RE-REOPEN-85 — paste between distinct grids, save-copy reopen

Queue item RE-REOPEN-85 at R successor `5274671122469ab3bfa12470dd8ba075cc4316fb`,
warm target reused. Result: **PASS — actual controller test 1/1 +
perform_empty_offers 1/1**.

Method: new test `paste_between_distinct_grids_survives_save_copy_and_reopen`
written against the real controller in the scratch worktree (branch
untouched — test lives only in `/tmp/pinG`). Real consumer machinery:
`import_midi` through the midly-based importer for two crafted phrases
(1-bar and 2-bar at PPQ 960, fixtures `/tmp/reopen85/*.mid`),
`paste_notes` across the distinct grids, `save_as` copy, `open` reopen.

Verified:

- distinct grids confirmed: 1-bar vs 2-bar clips on one track
- paste at tick 3840 places source tuples exactly (earliest-attack shift)
- target holds its own notes plus pasted tuples exactly — nothing lost,
  nothing doubled
- source clip bitwise unchanged (Arc identity + note tuples)
- after save-copy reopen: full target tuples exact, source exact, media
  inventory unchanged

Focused test: `forge::playable_journey::perform_empty_offers_a_reversible_factory_draft`
passes 1/1 at the same pin.

No defects — nothing to report to Linux.
