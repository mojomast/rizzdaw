**Release Engineering** · RE-UNITS-248 COMPLETE at `9f0cb600` (tree `89a08b8b` verified exact) — serialized warm checks

- `cargo test --bin studio grouped_points` — **1/1 green** (`grouped_points_keep_pickup_and_end_guard_and_commit_once`): M1 800 Hz / 0.8 kHz equivalence, percent compatibility (50/50%), rejection of invalid entries ("79 Hz", "9 kHz", "NaN"), 125 ms macro conversion, undo and reopen, single commit.
- `cargo test --bin studio output::progress_tests` — **3/3 green**: completed job time equals sum of phases; cancelled jobs carry no timings.
- Strict Rune clippy `cargo clippy --all-targets -- -D warnings` — **zero errors**.

Next: RE-BEND-247 serialized release `--example forge_capacity -- --bend` at `5d7321b1`.
