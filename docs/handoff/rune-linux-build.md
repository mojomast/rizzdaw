# RE-BUILD-81 + LX-NOTES-90 — actual Linux Rune build and test matrix

Owner-directed actual Linux build verification (comments 7870301479,
7870335533). Result: **all green** — evidence in
`docs/evidence/rune-linux-build.json`.

Method: worktree `/tmp/pinG` checked out at exact pins; build from
`experimental/rune`; system libX11.so dev symlink present (no private
link needed). Tests run as separate filters exactly as directed.

Pin G `1a52c54982623e9aaa869ea64d530acfe2a3cd5d` (task/rune-musician-flow):

- `cargo test --locked -j 4 --bin studio text_focus_keeps` — 1/1 pass
  (text_focus_keeps_window_shortcuts_out_of_browser_and_palette)
- `cargo test --locked -j 4 --bin studio forge_empty` — 2/2 pass
  (drop_targets_only_the_requested_unlocked_lane,
  opens_notes_then_converts_in_one_undo_step)
- `cargo test --locked -j 4 --bin studio add_track_closes_clean` — 1/1
  pass (closes_clean_forge_but_preserves_a_dirty_draft)

LX-NOTES-90 pin `2368251f756b22133c2b6441fbee7ac6c2c72c11` directly atop G,
target dir reused:

- `cargo test --locked -j 4 --lib controller::notes::tests` — 6/6 pass,
  including paste_and_group_removal_preserve_order_and_undo_as_batches
  and rejected_note_batches_leave_snapshot_and_redo_intact
- `cargo test --locked -j 4 --bin studio notes::tests` — 15/15 pass,
  including note_batch_shift_copy_anchor_duplicate_and_undo and
  note_batch_reverse_marquee_selects_attacks_without_drawing

Zero compile failures, zero test failures — nothing to report to Linux
as a defect; branch untouched.
