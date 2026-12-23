# AUDIT01 baseline record

- Baseline: `cb206c55f8e16af82db4da46c08d623d5139cf1c` (tree `7ffa88c98213a1f3714486fe2dd779de7dfb98a5`, parent `6bae058e5e00c35759c3370ff4ca6301f095e856`).
- Plan branch: `origin/task/s1-audit-plan` at `fedfcdcbf40df8ff1720a607206e69072d23238e` (docs-only children of baseline; plan not present at baseline).
- Clean tracked state at baseline: yes (`git status --porcelain` empty).
- History: not shallow; 6,615 commits reachable from all refs in this clone; 592 refs; 3,204 tracked files.
- Locks: root `Cargo.lock` SHA-256 `3b07e723292a175ad666206c556fc82b34b1dca9690ed2787050a72a703a35cb`; `experimental/rune/Cargo.lock` SHA-256 `b0c654d61f0bea29001dd3d168298299ab7e828f9b67662b6270e71c5abde916`.
- Integration tip observed: `origin/task/astra093-s1-integration` = `cb206c55` at setup time. Contributor branches newer than baseline are tracked separately and are not credited as baseline evidence.
- Plan file: `docs/rune/s1-audit-plan.md` on the plan branch, read via the results worktree (`docs/rune/audit01/` lives only on `task/s1-audit01-results`).
- Host: Windows; Rust 1.100.1 / cargo 1.100.1. Plan's Linux commands were adapted; limitations are recorded honestly.
- Project scope: unavailable with current `gh` token (missing `read:project`); issue text is read through `gh` read-only. No board edits.

## Build and baseline test inventory (lead)

- Command: `cargo test --locked --offline -j 2 --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio --lib --no-run --message-format=json` with `CARGO_TARGET_DIR` in private `audit-private/target`; exit 0 in 5m 33s on Windows.
- Protected artifacts copied to private `audit-private/protected/`:
  - library test executable `rizzdaw_rune-a86682d7bb4c02d5.exe`, 46,104,576 bytes, SHA-256 `f769896741f42e7455f37a03d2f15cfa9c965453249bbee3784d2a13d96fb45f`.
  - Studio test executable `studio-2b3815882bf40099.exe`, 119,781,888 bytes, SHA-256 `1bc91d999df9f61e4f7f03b4c6064f53119b328510fc9e4ace3f8dc9b4f54992`.
- `--list` / `--list --ignored`: library 513 tests / 24 ignored; Studio 1,153 tests / 9 ignored. Logs in private `audit-private/logs/`.
- These counts are for the combined feature set above; per-feature inventories are not yet claimed.
- Exact baseline tests executed against protected copies with `--exact <name> --test-threads=1` (all exit 0, 1 run / 0 failed / 0 ignored): `controller::stretch::tests::pitch_changes_pcm_without_changing_duration`; `controller::forge::tests::live_midi_refuses_print_without_silencing_or_history`; `controller::forge::tests::backing_print_stays_audible_after_toggle_history_and_reopen`; `pattern_panel::tests::edited_phase_wraps_with_pitch_but_accent_and_swing_follow_destination`; `forge::editor::tests::envelope_points_drag_to_new_times_and_cancel_restores`; `automation::tests::write_starts_on_play_and_stops_before_wrap`; `controller::save::tests::probe::intervening_edit_requires_snapshot_specific_completion`.
- No ordinary GUI launch, full suite, feature-split run, or GPU snapshot was run by the lead at this point.


## Storage note (resume)
During completion, C: reached 0 bytes free while writing docs. Rebuildable cargo target caches (`audit-private/target`, `baseline/target`, ~8.2 GB) were removed; protected executables/hashes/logs and all reports were preserved. Rebuild into a private target directory on a drive with adequate free space before further execution.
