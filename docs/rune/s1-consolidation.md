# #206 · Main to S1 consolidation decision

**Hold main.** Review cumulative slices in order; prefer one authorized fast-forward
to the independently qualified final SHA. This preserves merge resolutions and
avoids exposing intermediate states. The audited cut ends at S0 `d10308dd8`
(tree `e1578352543dd808595724bcc51dc9aaf7bb4eb8`); S1 remains open.
`origin/main` locally matches [the register](s1-register.md) at `0baab77ec`;
local `main` is stale (`6ea0dac54`). No live remote check.

## Review boundaries

Each row excludes its left endpoint and includes its right. Counts are reachable
commits / first-parent steps. These are review units, not proven build points.

|Range|Count|Keep together; replay at the right endpoint|
|---|---:|---|
|`0baab77ec..5af44c144`|219/219|Native edits `897511171` → dry backing `d24717c96` → adapter `1ac3f58da` and binding `dfea3d416` → stale playback/export guard `e8f56b1fe`. Workspace transactions `11ec5a8d1` → split/drop `ec3778201` → floating Compose. Print, undo, redock, restore.|
|`5af44c144..9bb29827b`|236/123|All 15 merges. `7ef448bfb` brings auxiliary checkout and aligned routing; `a5342a780` joins CLI/host and Studio; `495efc3ca` joins revision checks and Windows UIA. Replay grouped Mixer undo, reviewed Save As, stem cancellation and plan loss through RW24.|
|`9bb29827b..5f112d239`|103/103|CLAP checkout `bc69d89f3` → cache `5fafdbfdd` → identity `1a949df17`. Exercise mixed-edge cycles, compensated program continuity `0c8c38715`, unavailable insert swaps `d3f61fcde`, retirement and recovery provenance.|
|`5f112d239..d39538b44`|4/4|Keep Forge failure fixture `8fb07a548` with publication guard. Fork here: older `0cf045365` is evidence only.|
|`d39538b44..83a1d4bbd`|96/96|CP1: deferred layout flush, path/modal ownership, recovery siblings, MIDI admission and exact note hits. Close/reopen after interrupted edits.|
|`83a1d4bbd..3de569e34`|20/20|CP2: Browser slot → Grains MIDI preparation → verified WAV handoff. Exercise pending Forge/Strings edits, Mixer popup Escape and floating roll focus.|
|`3de569e34..5bd81b0e0`|27/27|Through CP3c: activation/readback serial → pinned inspector; Mixer pending edits → channel switching. Check stale input, preset manual bases vs automation, theme and navigation.|
|`5bd81b0e0..3e3f2dee5`|14/14|CP4c: `70ed83ca6` spans recovery, patterns and catalog; retain typing/test fixes and `3e6de2c45` late scan fence. Replay torn checkpoint, canceled retry, Return/UIA and wheel → one undo.|
|`3e3f2dee5..d10308dd8`|1/1|Register only. No successor evidence transfers to CP4c.|

If staged main promotion is mandatory, require the same gates at **every**
endpoint and advance only from its exact left SHA. Fold failed intermediate
cuts forward on staging, never skip their dependencies. A first-parent-only
pick list misses 113 commits; a squash loses ancestry. For S1 append exact
base/head/tree receipts per concern. `62c045c5e..87dba14eb` (#21/#30) and
`62c045c5e..e37ba1c73` (dispatch) are separate lines: reconcile on the chosen
tip and rerun relocated/replaced imports, preview cancellation and inert vs
enabled Inspector rows together. Keep recipe adoption and #204/#207/#208
decisions separate; require a fresh diff and witness after any base change.

## Gates before movement

1. Recheck actual main and candidate ancestry, tree, lock hashes and protected
   diff. Require integrator/CR review for root workspace, scripts, core API or
   format changes. Rune's own manifest/lock **did** change: preserve register
   pins, optional features and Windows accessibility. Check default and both
   features together. Preserve serial/resident defaults, CR-006, reference
   renderer, `ParamBlock`, Forge mappings/DSP and telemetry. No callback panic,
   allocation/free, locks or I/O; verify processor retirement off callback.
2. On the exact candidate run `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1`,
   `cargo test --locked -p rizz-persist --features fault-injection` and
   `cargo test --locked --manifest-path experimental/rune/Cargo.toml` again
   with `--features workspace-experimental,manifold-experimental` as well as default.
   Repeat crossing journeys on the final binary, including old project → edit →
   Save As → reopen, stale completion, playback vs export, callback budgets,
   IME/modal/floating focus and native Windows UIA. Keep #164's 25 vs 24 open
   until resolved. Record failures, SHA, environment and independent witness;
   #205 automation, musician acceptance and release approval are distinct.
3. Retain prior SHA/tree, qualified binary and untouched project/media copies.
   Before landing, stop at the last accepted tip. After landing, suspend rollout;
   an FF has no single merge to revert. On a fresh rollback branch at the exact
   landed tip, apply `git diff --binary --full-index <landed> <prior> | git apply --index`
   (binary-safe shell), compare `git write-tree` with `git rev-parse <prior>^{tree}`,
   then commit, requalify and review normally. Undo dependent suffixes together.
   If main advanced, reconcile intervening work separately; never reset shared
   history. Preserve newer saves separately; test the prior binary on copies.
   Reintroduce via reviewed inverse of rollback plus fixes, since ancestry remains.

## Local audit only

`git rev-list --left-right --count 0baab77ec...d10308dd8` → `0 720`;
`git diff --shortstat 0baab77ec d10308dd8` → 614 files, +199871/−4375.
`git diff --check 0baab77ec d10308dd8` and
`git diff --exit-code 0baab77ec d10308dd8 -- Cargo.toml Cargo.lock rust-toolchain.toml deny.toml scripts crates/rizz-core crates/rizz-persist docs/schema docs/changes`
both exited 0. `sha256sum Cargo.lock experimental/rune/Cargo.lock` matched
both register hashes. No builds, qualification or rollback rehearsal.
