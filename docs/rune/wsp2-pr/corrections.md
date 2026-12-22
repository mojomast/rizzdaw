# Three regression-first corrections · isolated from C

All three are independent descendants of `d39538b44cc913beba730eb5e9d3db0e0bec5e92`. No production or test changes were taken into the integration checkout. The red tests changed test code only. Astra owns these Studio bindings; Shared retains its VM and the Mac owners retain native verification.

## #8 · fractional wheel on cohesive Forge lanes

`cb7fb6e67` → `bebb9878b` preserved `crates/rizz-vm/src/forge/control.rs::DiscreteStepAccumulator` and VM tests. `experimental/rune/src/studio/forge/cohesive.rs::finish_lane` instead sent every fractional packet directly through `step_gesture`, then `wire` rounded each packet independently. On the mounted dock Filter 1 Mode lane, −40 logical units moved Low → Band; four −10 packets should leave the first three unchanged and reach Band on the fourth. Actual: still Low. Fine wheels could appear dead.

|Revision / tree|Local Studio test SHA-256 · bytes|Outcome|
|---|---|---|
|`1e43149e938ede259b7091cf3abbd5cb4b2d741f` / `77ad1d90e29e4b173d1a99d59afeb2704137488c`|`428267ede7d145d3be066b9c4220971946577efd286afe99d4fe1d146f4e5100` · 225462816|FAIL 1/1, exit 101 at fourth packet.|
|`ff2206cd071b13a5cbd767f61220f1bf8d72e943` / `3219064ffaa25548bdefc3e83482475ca8d3a005`|`256ef03555d0719191e52f42a2ce7315f21b39811859b50381b7bc60355c2e21` · 225477640|Fourth packet fixed. FAIL exit 101 in added boundary control: Low can still step back to Off.|
|[`bcbdfb21ef4cac01b655489100173cbd99051ee8`](https://github.com/mojomast/rizzdaw/tree/bcbdfb21ef4cac01b655489100173cbd99051ee8) / `d3b7016e966f3ca4a1582e20db6617c876d15562`|`9d85771b86c542fe641440ae4dc8a535bb4998d2243c27c96da17468489e6259` · 225479872|Test setup now explicitly reaches Off. PASS 1/1 and 4/4 adjacent tests.|

`task/astra093-wsp2-wheel-check`: one pending accumulator in `controls.rs::State`, bound to target, descriptor and draft edit revision. `cohesive.rs` uses the canonical accumulator inside the existing guarded `edit`; no partial write. Clear on superseding steps, focus changes and cancellation (`dock.rs` covers roving focus). Tests include no-op lower-bound input superseding a fraction, unchanged committed patch and revision, and cancellation. No preset format, DSP, VM or automation changes. Check non-docked focus, real hardware, preset replacement, other scalar surfaces, Apply/history/reopen and responder accessibility before promotion. No claim for press-time modifier changes mid-drag.

Test prefix `forge::editor::tests::`. Primary `pointer_steps_choice_and_toggle_lanes_docked`; additional `docked_voice_entry_owns_navigation_and_returns_to_glide`, `forge_access_wheel_retargets_docked_keys_and_resize_anchor`, `docked_editor_keeps_one_arrangement_stop_and_keyboard_edits_all_pages`, `short_dock_exposes_zoom_and_keyboard_cancel_without_a_print`.

## #13 lifecycle review · workspace persistence

The portable host's `session.rs::{close_request,quit_request}` flush layout on accepted native requests. `Studio::proceed` directly issues approved `Tx` exits that bypass those hooks. `layout.rs::save` can defer 1.5 s. Prime a closed browser in a fresh profile, open it, mark layout dirty, request immediate Quit and reload `Layout` from disk. Expected open, actual closed. This is a preference loss; no song data loss demonstrated. The test additionally checks the dirty Close prompt defers the write until approved Discard, then verifies the workspace preference survives.

|Revision / tree|Local Studio test SHA-256 · bytes|Outcome|
|---|---|---|
|`feddd5e0463364ded7b337c4c79bb6f83e322050` / `ae90e58db8cdad319d0b493f8ddb74cdf7d35b74`|`d22ee1ec163f6135c83620ab7a5be15a9f4b02659aa6b8d4afcb8a732988cc69` · 225508808|FAIL 1/1 exit 101 on immediate Quit; later case not reached.|
|[`ca3cf6169b88eda2514a9de759d0024649e07f37`](https://github.com/mojomast/rizzdaw/tree/ca3cf6169b88eda2514a9de759d0024649e07f37) / `e00dc00a83783b3110a49dc262771df045242419`|`36d32ec9ec03ce4b649047b1cd8e50d9d09f99eb84b66a8904f9700781434ea6` · 225508144|PASS 1/1 both paths, 3/3 adjacent tests.|

`task/astra093-wsp2-layout-check`: `experimental/rune/src/studio/session.rs` flushes pending layout via the existing unthrottled writer after the transition guard and before approved Close or Quit. No change to song save/discard policy. Test prefix `session::tests::`. Primary `approved_exit_persists_the_last_layout_change`; additional `dirty_close_save_as_completes_and_continues`, `appearance_survives_project_open_and_new`, `relocation_replaces_stale_recent_entry`. Test runtime state transitions and disk reload only. Check actual window destruction, grouped floats, failed writes, immediate relaunch and native close on each platform.

## #8 · release handle moves against the pointer

[Review 4982055438](https://github.com/mojomast/rizzdaw/pull/8#discussion_r4982055438) was marked resolved for the old desktop demonstration. In Studio `experimental/rune/src/studio/forge/adsr.rs::handle` passed positive rightward travel to every time control. `crates/rizz-vm/src/forge/envelope.rs::handle_layout` places ReleaseStart at gate-off divided by total time, so a longer release moves the junction **left**. On mounted ENV2, dragging left 32 logical points shortened 200 ms to 179.594 ms instead of extending the tail.

|Revision / tree|Local Studio test SHA-256 · bytes|Outcome|
|---|---|---|
|`ffb1797f38f9b6588f60c3a53e2b1fa1c88b0353` / `9d9c0b8a7b63b4ec7fd2cd00b25ed7eb38520e71`|`e1a1ad7eeb43ec7c571f360b7ca9841a16960e45148052c2e68ffd0e63cc1fca` · 225444648|FAIL 1/1 exit 101 at left drag.|
|[`ec86fd32c2dffaefe3d9315f13318cecdd6fac4a`](https://github.com/mojomast/rizzdaw/tree/ec86fd32c2dffaefe3d9315f13318cecdd6fac4a) / `50e657d05915ccd440e000d933deee4dc4471b02`|`18a0a9f490416df030b48f7856c848c8a0a2abdc408234107c36890aba617314` · 225449608|PASS 1/1, both directions and cancel.|

`task/astra093-wsp2-release-drag-check` reverses the host travel sign only for ReleaseStart. `forge::editor::tests::envelope_points_drag_to_new_times_and_cancel_restores` checks attack, decay/sustain, release time and junction position, cancellation and unchanged sustain. The normalized preview can still rescale; this test establishes direction, not pixel tracking. No change to VM geometry, DSP or the separate standalone adapter. Check ENV1/3, Apply, reopen and physical input before promotion.

## Check boundary and handoff

- Serial Linux test-only `rustc --edition=2024 -Cdebuginfo=0` using cached dependency fingerprint, extern paths and dual-feature cfg flags, existing Rune library SHA-256 `f2f86ff85a755a8ed59f82a3d983aa5277ac1d963b75f5633aff42788dfde823` and `--crate-name studio --test experimental/rune/src/bin/studio.rs`. Initial direct invocation lacked `CARGO_BIN_NAME`; compile failed before testing, corrected to `studio`. Private local wrapper command `CARGO_BIN_NAME=studio python3 -B .wsp2-wheel.py HEAD TREE PARENT [test_suffix]` (wrapper resolved outside repository; parameters expanded to the exact values above). Each executable `--list` then `--exact <qualified names> --test-threads=1` with positive discovery. Verified `git rev-parse HEAD HEAD^{tree} HEAD^` and `git status --porcelain -uno` around execution. Changed-file `rustfmt --edition 2024 --config skip_children=true --check` and `git diff --check` passed after formatting.
- **Independent reproduction required** on each proposed source: `cargo test -j1 --release --locked --manifest-path experimental/rune/Cargo.toml -p rizzdaw-rune --features workspace-experimental,manifold-experimental --bin studio -- <fully-qualified-name> --exact --test-threads=1` with names above. NOT RUN here: clean Cargo build, combined source, independent reproduction, clippy, Windows `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1`, native hardware and monitored listening. Bounded local compiler checks cannot substitute for those gates.
- No contract change or dependency request. I did not access forbidden sources (§0.2). [Proposed sequencing](README.md) requires a separate promotion decision.
