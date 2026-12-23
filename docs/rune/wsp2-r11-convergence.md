# Round 11 · Convergence register · 2026-12-23 UTC

**F passed independent engineering verification.** [RE2 closeout, 02:37 UTC](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976660083). Use `task/astra093-r11-followup` at `a2404045f1a708a9da3b524d5e9460e7093d65c1`, tree `01143070286f07d65af94733235cf94de51e3d30`, parent `f8d1aca912007df6f0abb373a929daedf12f4c9c` for **unstarted** evaluations. Linux x86-64 release Studio SHA-256 `f4b23902ee4e574ff581503a8a6e2bb99801a65c98e5b4e49081c49bcb68b914`, 98,412,160 bytes.

**Evaluation handoff, 02:39 UTC:** [Baba](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7976715190) and [Windows](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7976715208) received the same F pin. Both acknowledgements pending. If an operator already began K, finish that session on K and report its revision. Do not retarget it, start a competing build, or combine results across revisions. Windows also requires Kyle's idle window and verified containment.

## Preserved engineering baseline

**Frozen K:** `task/astra093-r11-qualified-src` at `543e6752990b2117de96262982efbd3caba28a77`, tree `b0af813bd2237cf1ef615465ff774863aee6c611`, parent `4516ff443ce5a86368368b2085a77cdef9748e4b`. [RE2 engineering assignment](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7973973805) · [ACK 00:55 UTC](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7974117373) · [early evidence request](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7974157952).

**K Linux x86-64 Studio:** [RE2 receipt 01:24 UTC](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7974840361), SHA-256 `91aed24550c9365cccfcaaafd5f150ae1262547936f09ee2d09aa92378d598c6`, 98,407,832 bytes. RE2 reports `cargo build --offline --locked --release -j1 --features workspace-experimental,manifold-experimental --bin studio` exit 0, exact triple and tracked cleanliness across build and artifact copy. [Closeout](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975493985) confirmed Rust 1.100.1, both locks, each replay process pointing to the K artifact and final clean status. Astra matched the reported triple and locks to frozen K. Bytes remain private on RE2.

**Earlier K admission 01:31 UTC:** both original blockers passed on the same release executable. [Baba](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7975015792) and [Windows](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7975015793) were admitted to K. RE2 closed K with six failed Studio cases and [acknowledged isolated F verification](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975518694) at 01:51 UTC.

## Acceptance matrix

|Milestone|Current evidence|Decision and next required evidence|
|---|---|---|
|Implemented source|**Verified** K, 78 commits since C. F adds three isolated corrections (81 commits, 66 files, +8730/−1029 from C). Both locks and protected roots match.|Preserve both exact triples and attribute results to the tested revision.|
|Independent executable|**K and F built.** RE2 exercised each release in separate X11 runs.|[F executable identity](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976504143) and process matches below.|
|A · Strings production integrity|**Passed on K and F.** [K X11 replay](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7974916393): owner-removing Undo refused, both actions reachable, New and Close deferred. Cancel then Undo removed the owner; tempo fork retired Redo. New and Close returned to ordinary dirty decisions. Original bytes unchanged.|[Expanded K matrix](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975268099): shortcut, toolbar, menu and palette Undo; Apply once, Undo/Redo, destructive Redo refusal, unrelated tempo history, two-track draft isolation, locked refusal and Cancel.|
|B · Grains production keyboard|**Passed on K and F.** [K X11 replay](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7974939698) at 760×320: one Tab from the active tab focused visible Prepare without firing it. Enter prepared, keyboard Example wrote no project or media, keyboard Print completed across an in-flight workspace switch. Tracks 3→4, one new clip. Cold reopen retained both lanes.|Independent K measurement below. Close during pending import remains a separate check.|
|Additional K defects|K lost focus on standalone Grains entry and score clicks. Palette restoration depends on the opener and IME state. Two Grains picker cases shared a test-ordering error.|[F release replay](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976583112) passed the three affected paths and the Forge import control. See [input distinctions](#isolated-focus-and-dialog-verification).|
|F engineering verification|**147/147 selected Studio tests passed**: [six previous failures](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976223834) plus [139 other K names and two menu controls](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976436998).|[F release passed A, B, save, quit and cold reopen](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976660083). No critical integrity defect reported in scope.|
|Baba|**F admitted for fresh evaluation** via [independent brief](wsp2-r11-independent-session.md).|Await revision, local build, conditions, original and prior-work revisions, independent comparative scores and recommendations.|
|Windows|**F admitted for fresh qualification**, subject to operator idle window and verified containment.|Separate [Windows procedure](wsp2-r11-windows.md). Await local executable identity and tested first playable card; complete native programme thereafter.|
|Kyle|**Awaiting tested Windows card.** Existing C launch stays available.|Kyle confirms personal session, actual listening conditions, work retained, usability and product decision. Native automation cannot substitute for his verdict.|
|Mounted, library and other production journeys|**K Studio ordinary: 139 passed, 6 failed, 0 ignored** from 145 selected. All six reproduced individually. [Initial results](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975127404). Studio fixture 3/3, library ordinary 2/2, lifecycle 1/1, separate supplemental controls 7/7.|Full qualification withheld. Genuine crash recovery and stale print-target challenge remain open.|
|Real-time reliability|**HOLD.** Two C deadline misses. K lifecycle sentinel passed with no skips or interruption.|Apply the separate [reliability criteria](#reliability-and-promotion) below.|
|Main integration|**HOLD.** No merge recommended at this stage.|Source reconciliation, compatibility, native and repository gates, musician and owner signoff, reliability disposition and rollback evidence.|
|Distribution|**HOLD.** Current packaging does not reproduce dual-feature Studio.|Separate artifact parity, legal notices and grants, delivery/rollback rehearsal and explicit publication authority.|

**K Grains evidence:** RE2 measured 771,840 frames at 48 kHz (16.08 s), stereo float32, first active frame 2,400, channel peaks −14.65/−17.58 dBFS, no nonfinite or clipping samples. SHA-256 `7de105c46f82813e82759c2c74b22cdf3478f251f610f75b5f9ead24e10398c1`. Offline measurement only; listening unassessed. Cancelled import created no empty lane, valid import created one audio lane, and Strings remained printable and restorable.

**Preserved intermediate I:** `task/astra093-r11-integrity` at `96b6ee2aa8e085f9888b3112ab7ec60e5dfe087e`, tree `3541b73405f57b1b078f9e6cdd566251b4b8fcde`, parent `d003a7cf24edc49162708f819c77e8abd1476941`. [Held before new work](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7973817893) on receipt of the second R finding. Never retarget admitted work.

**Frozen defective R, never admit for evaluation:** `task/astra093-r11-i` at `db0d2fe7593973694ee523a9707296ea6106b804`, tree `a3e4d1161e78dc0677d163ca49cfea6582018343`, parent `6114c69e1c82ef286e756bf595c30e7880e6f968`. [Source record](wsp2-r11-execution.md). [RE2 confirmed a trapped Strings draft](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7972637572). Do not repeat the trap on R. Preserve the isolated correction and test-only branch below too.

## What has actually reached each stage?

|Stage|Latest confirmed revision and evidence|Outstanding for admission|
|---|---|---|
|Implemented and metadata checked|**K**, clean, remote verified. Workspace and paired configurations checked with cached dependencies. **F** independently compiled with both features.|See the acceptance matrix for execution results.|
|Coordinator GUI|**S** `5804d1973`, 93 Studio tests and isolated genuine Linux keyboard smoke via direct compiler. [Receipts](wsp2-r10-execution.md).|S → R: 30 commits, 42 files, +3969/−323. Includes new production controller, project, instrument, keyboard and Mixer behavior.|
|Independent compilation and execution, isolated only|RE1 release handle `ec86fd32c` 1/1, layout `ca3cf6169` 4/4, [wheel](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7970451240) 5/5, drums `a353f3d68` 8/8, separate staccato receipt. No candidate-level credit.|Repeat four layout exacts on K. RE1 lane complete.|
|Independent release application and GUI execution|**F**, corrected focus behavior and both blocker replays above. Historical **R**, RE2 locked Rust 1.100.1 `-j1` both features. R SHA-256 `d97f196f8730ba081228b49091d8929da8d9dd55bc7162ea8d18b086919b7ec5`, 98348464 bytes. **FAIL** draft ownership/exit and narrow Grains entry.|[R GUI closed](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7973792588). No mounted/lib build on R. Separate K results in acceptance matrix.|
|Independent mounted Studio and library execution|**F** 147/147 Studio selected, **K** 139/145 Studio selected. Fixtures and library results belong to K. [C `d39538b44` genuine release, mounted Studio and lib](wsp2-qualification-d39538b44.md) remains the historical baseline.|Do not repeat full C timing, fault injection, historical delivery or CLI parity to prove unrelated UI changes.|
|Windows native|**C**, [first-play](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7970075720), [native report](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7970319605), [coverage clarification](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7971942020). Both features and mandatory accessibility; physical palette, save, history, Save As surface and transport; UIA enumeration; approved insert/editor/bypass. Digest/bytes remain private.|[Isolated Windows plan](wsp2-r11-windows.md). Page hotkeys and cold instance recall are predecessor-only. UIA actions, automation, two-instance/auxiliary checks and direct PDC measurement unrun. DPI, lifecycle, recovery and relocation also require corrected evidence.|
|Independent musician|**C** [original Round 10](wsp2-r10-findings.md): comparable core 77.5, workspace 67.5; listening unassessed. No subsequent score or monitored verdict.|Preserve baseline and use the same rubric on the verified correction. No credit for operator replays.|

### Confirmed exit blocker and bounded correction

At 1280×720 in a saved empty project, Edit → Add Strings → Instrument → Glass Bow (unapplied) → Edit → Undo removed the owner. Tempo-up replaced Redo. Neither Apply nor Cancel was reachable, Ctrl+N offered no way forward, and native X11 Close deferred while demanding that decision. [Preserve R; finish the assigned replays](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7972657065).

`task/astra093-r11-repair` at `9dd0e1424d384835757d03e4257c98f98f9d59bc`, tree `c9d103729332dc639ffaf2b7a9da44a5857737e6`, parent `27035cf4127de782b528eeeb4342d33ed03c2a4e` (regression on R). Document Undo/Redo from Edit, shortcuts, command search and top controls share a draft check before invoking the controller. Local instrument history remains separate. Five Studio files only. `git diff --check`, changed-file `rustfmt --edition 2024 --check --config skip_children=true` and guarded cached `rustc --edition=2024 --emit=metadata` library + Studio test base and pair passed. No linked correction, no runtime pass, no candidate replacement.

**I** is a separate descendant of the preserved correction. See [owner lifetime audit and controls](wsp2-r11-integrity.md). Changes: shared draft rollback, owner-safe selection and history including unrelated tempo steps, unreachable-owner discard, hidden Grains print completion, capture destination protection, mixer release and macro drag identity. `git diff --check db0d2fe75 HEAD` and guarded serial cached `rustc --edition=2024 --emit=metadata` library + Studio test × base/workspace/manifold/pair 8/8 passed. No linked I test or application reported yet. Three local Manifold files have existing formatting differences. The supplemental Q changes are separate.

I delta checked by `git diff --name-only`, `--shortstat`, `--check` and `git rev-list --count` against C (75 commits, 66 files, +8632/−1027), S (35, 48, +4951/−481), R (5, 19, +1002/−178) and isolated repair (3, 19, +953/−184). All paths under `experimental/rune/src/`, Rust only. R → I changes only `bin/studio.rs` and `studio/`. Root and nested lock blobs `bc7a96fb21e969c8891bba3010840453467cffcd` and `8c4a4d0f1a9d40b72b5c8bfbf3d4febbd304febc`. Protected roots, library, engine, controller and dependency declarations unchanged.

### R closeout and K delta

RE2 confirmed standalone Ctrl+5 reached `part-score`, Enter edited Decay, print yielded 54,000 stereo frames and Restore removed the clip. Compose Ctrl+5 focused Notes. Immediate native close deferred at print start, with exact in-flight timing unproven. Gravity copy reuse and reopen, automation write/discard, stale export refusal after sibling Save As, and fresh delivery passed. Compact routing used `R`; summary and first-Undo text were not visible. Audio evidence virtual/offline only.

At 760×320 after verified import, 45 Tabs from `wui-tab-grains` reached Arrangement and collapsed Compose. Pointer fallback allowed keyboard Example/Print; 99,840 stereo frames reopened. K routes plain forward Tab from the active Grains tab to the live Prepare control, leaving audition and printing explicit. Check visibility, actual focus, no activation on entry and keyboard continuation through Example/Print. Test `narrow_compose_tab_enters_verified_grains_without_starting_a_job` mounts Studio at this size. The test sets initial tab focus; the independent GUI must also reach the tab.

`git diff --check`, `git diff --name-only`, `git diff --shortstat` and `git rev-list --count` against K: C (78 commits, 66 files, +8708/−1027), S (38, 49, +5027/−481), R (8, 21, +1081/−181), isolated repair (6, 21, +1032/−187), I (3, 5, +79/−3). All changes since R confined to Studio; same two locks as I. `rustfmt --edition 2024 --config skip_children=true --check` on the five I → K files passed. Guarded cached `rustc --edition=2024 --emit=metadata` library + Studio test × paired/workspace 4/4 passed. No independent runtime credit. Windows `scripts/check.ps1` still outstanding.

### Historical K dispatch

1. No additional R, intermediate or Q builds. Preserve prior evidence and any active work separately.
2. After the capacity check, RE2 alone takes K in a new isolated checkout, target and profile. Run the commands below at K, app first. Require non-test Cargo artifact path, SHA-256 and bytes, then both blocker replays including the [owner and history sequence](wsp2-r11-integrity.md#strings-verification-order-for-one-successor), native close, print and restore, original preservation, validated recovery, edit/save/quit/reopen and delivery. Preserve the application before and after the single test build. Main harness results and exact first failures only, no private paths. No microphone or physical capture. Positive discovery includes injected MIDI and a fake-backend audio take.
3. [RE1 independent review](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7973837475) of I complete. Recommended runtime qualification; no additional demonstrated blocker. Probe unchanged-value Apply, same-track mixer changes with draft and Grains import retirement. Conservative refusals and stale-edit risks remain distinct from lost edits. Untouched plugin, Forge, automation, recovery and modal paths do not acquire runtime credit from static review.
4. Admit Baba and Windows promptly after genuine K identity and both blocker journeys pass, unless another material evaluation blocker has been demonstrated. Do not wait for the remainder of the harness, packaging or unrelated reliability work. Keep both earlier environments intact; separate native isolation and operator availability still required. Original musician method below; disclose no engineering solutions or targets.

Focused residual challenges, not confirmed defects: stage on B, select A, Undo/Redo unrelated history, return to B and Apply exactly once; verify A unchanged and one Undo restores the pre-Apply document. A floating Browser could drain print completion before the main poll sees an empty slot; immediate reuse could transiently defer Close on an unrelated import. Distinguish that notice from wrong-project adoption or an actual exit trap. Neither warrants changing K without evidence.

### Isolated Studio evidence

[RE1 compact drums](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7973120424), 00:17 UTC. `a353f3d683110d539982fcba7d6b74a62041cb56`, tree `7f786964577ca67a8b288222b883945ff23f317b`, parent `da55d43ef7f32c57496e2e69a0a8b3e2c46f4f18`. Locked dual-feature release `-j1`, separate guarded root clean before/after. Studio test SHA-256 `8dc7f63ea11736107584890f19a37ba18093e23e673767af8f8b83c1358d6332`, 83928584 bytes stable. `drums::tests:: --test-threads=1` 8/8 including `short_editor_keeps_every_pad_between_velocity_and_sound_controls`. Stable patch IDs match the integrated layout (`da55d43ef` → `e08f30563`, `da69563763be6c13db45b286a7e9f043d208c4bc`) and mounted scroll presentation (`a353f3d68` → `88dbf944f`, `2bfa0cae0f98c597b8c788f9886616ad9408124b`).

[RE1 release handle](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7972169054), 23:42 UTC. `ec86fd32c2dffaefe3d9315f13318cecdd6fac4a`, tree `50e657d05915ccd440e000d933deee4dc4471b02`, parent `ffb1797f38f9b6588f60c3a53e2b1fa1c88b0353`. Clean pre/post, isolated locked release feature pair `-j1`, 30m36s. Studio test SHA-256 `4e1ab90f049c207b596bfd4ba33d1e190f78f003b0872301b0197f3fe4716b38`, 84018960 bytes. `forge::editor::tests::envelope_points_drag_to_new_times_and_cancel_restores` discovered once and passed exact, single thread. Stable patch IDs match both the integrated test (`ffb1797f3` → `bd402c2d9`, `787ce0b59a2d8c9cf9c1f5aff88dd5d23639657a`) and fix (`ec86fd32c` → `9224660cd`, `5246650926ee70117c010ae53a7c987413b4343f`).

[RE1 receipt](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7971384314), 23:13 UTC. `ca3cf6169b88eda2514a9de759d0024649e07f37`, tree `e00dc00a83783b3110a49dc262771df045242419`, parent `feddd5e0463364ded7b337c4c79bb6f83e322050`. Tracked clean pre/post, locked release feature pair `-j1`, build exit 0 in 30m54s. Studio test SHA-256 `ba1d6a197c6a15cf30f89f605e374b0f84d61ff0fc24bbdbc6dc9fc258984454`, 84024152 bytes. One exact discovery and pass each under `session::tests::`: `approved_exit_persists_the_last_layout_change`, `dirty_close_save_as_completes_and_continues`, `appearance_survives_project_open_and_new`, `relocation_replaces_stale_recent_entry`. The isolated tip is **not** a direct ancestor; verified stable patch ID `2e140a5bfd594720e827a642bbd2b7e9a487d854` matches integrated `cc1888760`. Later session changes still require the R checks.

## Queue and admission order

The K queue below records the original handoff and evaluation method. The current F handoff at the top of this register governs fresh starts.

1. **RE1 · complete.** [Explicit handoff](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7971984927) of the unstarted R tests, [accepted](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7972020658) and [confirmed](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7972031071). No R build on RE1. [C `rt_safety` 19/19 and `key_meter` 1/1](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7972310493) passed. `crates/rizz-engine` and both lockfiles unchanged C → R. Neither suite establishes live key-input identity or bounds the mixed callback's deadline misses. [Standby and RE2 follow-up](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7973385795).
2. **RE2.** [C closed](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7971212876); [S never started, R Studio admitted](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7971909984). Verify effective changes, active file and original digests, accepted/rejected history, cold reopen, relocation and nonzero output by channel/frame measurements. Listening requires a monitored path. Fixtures only with an existing authorized project-owned module.
3. **Astra · K-REVIEW.** Reconcile each binary with recorded provenance and the [diagnostic replays](wsp2-r11-runtime-challenge.md). Capture exact input and outcome on the corrected executable. A trapped draft or unintended write blocks admission. Never replace an active source.
4. **Baba · K-MUSIC.** [C preserved, S never started, R held](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7971915850). Start only after explicit admission on the verified correction. Existing authorized local build only; no executable transfers. Use the same conditions and comparison categories as R10. First a new original GUI composition from blank, iterative editing, save, quit, reopen and export. Then meaningful arrangement, performance or mix revisions to separate copies of prior work; compare preserved originals, saved edits, fresh reopen and exports. Lock unaided narrative and verdict before directed diagnostics. Separately give only the quoted briefs of [F, B, G, M, H, K](wsp2-r11-journeys.md), one at a time, no control names, expected route or target scores. Treat repeated exposure as learned. Distinguish keyboard-only, screen reader, monitored audio and virtual conditions. Missing conditions remain unassessed.
5. **Windows Integrator · K-WIN.** [S never started, planning only](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7971942020). After engineering admission and operator availability, follow the [two-choice local launch and qualification card](wsp2-r11-windows.md). Can run alongside independent musician work on a separate host. Keep all prior projects, card and executable intact.

## Exact build and discovery contract

Each host uses the full triple and tracked-clean check before and after every stage, in the actual working directory. Rust 1.100.1, original locks, reference renderer, isolated checkout/target/profile and private evidence. Match Cargo package, feature pair, binary type, release profile and executable path. Preserve SHA-256 and bytes before subsequent stages. Save stdout locally per stage, without overwriting receipts.

```text
RE2 K-GUI: cargo build -j1 --release --locked --manifest-path experimental/rune/Cargo.toml -p rizzdaw-rune --features workspace-experimental,manifold-experimental --bin studio --message-format=json
RE2 K-MOUNT: cargo test -j1 --release --locked --manifest-path experimental/rune/Cargo.toml -p rizzdaw-rune --features workspace-experimental,manifold-experimental --lib --bin studio --no-run --message-format=json
```

On each RE2 test executable save `--list` and `--ignored --list`. From the clean K root use `python3 -B <ledger>/docs/rune/wsp2-r11-discovery.py --corrected studio <all> <ignored>` and repeat for `lib`. The [selector](wsp2-r11-discovery.py) reads pinned source history and local stdout only. Review tab-separated lane and full name. Pass ordinary names as separate arguments to the **same** binary with `--exact --test-threads=1`. Run eligible ignored names separately using `--exact --ignored --test-threads=1`; never enable the entire ignored bank. Include `--nocapture` and retain stderr locally on the single lifecycle exact. Require matching individual outcomes and positive parent totals equal to unique selected names, not just exit 0. Failed listings, partial harness runs and unexecuted fixture tests stay open.

Static inventory vs S: R 32 new Studio declarations; I 45; K 46 (43 ordinary, 3 fixture). Each has 2 new library declarations (1 ordinary, 1 lifecycle). Include all eight `session::strings_pending_tests::` cases and two recovery journeys. Simulated additions to actual S Studio listings plus synthetic library input checked CLI selection, R/I rejection at K, missing, duplicate, ignored and foreign controls. This does not count as K discovery or execution.

### Independent K qualification

[RE2 consolidated receipt, 01:41 UTC](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975268099). Linux x86-64 Rust 1.100.1, `--offline --locked --release -j1`, paired features. Astra checked the reported triple and SHA-256 of both lockfiles against the clean K checkout. Every listed failure also reproduced on a second individual run with isolated HOME/TMPDIR. The actual 145 ordinary Studio selections resolve the earlier count discrepancy. Keep all six failures in the original total.

|Binary or probe|Actual discovery and result|
|---|---|
|Studio harness|1,038 total / 6 ignored in full inventory. Ordinary batch exit 101, 139 passed, 6 failed, 0 ignored, 893 filtered.|
|Approved project-owned module|`95de2044ea74f14801ea65cd604319f803b0dcff3c8d07ce54a931375765c1f1`, 5,223,112 bytes. Initial `.so` attempt failed before scan. Same bytes under required `.clap` name: three approved fixture probes passed.|
|Library harness|`55a5917ea8a60852a91964a6bc3d386422642b15a71e5c40ece653c8decde0b3`, 27,793,976 bytes. 484 total / 18 ignored in full inventory. Two ordinary passes and one exact ignored lifecycle pass, stderr retained.|

**Genuine K journeys:** RE2 passed keyboard Strings print/restore and close during print, automation write/save/discard, compact return/send history and detector choice, Gravity collection/revisit/reopen, sibling Save As, stale export refusal and fresh delivery. Four tracks/four media reopened. Master and four stems each 384,000 stereo frames at 48 kHz, nonzero, no invalid samples or clipping; master SHA-256 `090dccb1d1189187123a2ca5da2da5d8ab642b9ae652a0c254a822c6e8fe8281`. Listening unassessed. Mounted stale-print refusal passed. Genuine stale-target skip and interactive crash/reopen remain unexercised on K.

### Execution cross-check

**K original failure record, 01:35 UTC.** RE2 reported locked paired-feature `-j1` release Studio test binary SHA-256 `7d901417bcd1e259034d9f6d8f8183330cb80d034e541296a40df2e4ff84208e`, 84,919,048 bytes. Exact source clean before and after. `--list` 1,038; selected 145 ordinary and three fixture names. Ordinary 139 passed / 6 failed / 0 ignored. The six below also failed separately using `--exact --test-threads=1`. Retain these results regardless of subsequent diagnoses. [Bounded K application checks requested](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975175340).

|Failing Studio test|Observed|Distinguishing check|
|---|---|---|
|`commands::create_in_place::menu_mnemonics_add_strings_and_reopen_both_tools`|`arrangement` instead of `wui-tab-grains`|Enter Grains via View mnemonic from standalone Notes versus already mounted Arrange. `art.rs` requests Arrangement focus on mount while `commands.rs` requests the active tab. This precedes the verified B replay.|
|`grain_panel::sources::tests::grain_import_keeps_strings_lane_clear_for_print`|No file dialog open|Identify whether initial picker or retry was missing. K GUI cancellation and successful Strings import passed.|
|`grain_panel::sources::tests::grain_import_preserves_forge_and_its_pattern`|No file dialog open|Check same picker path from Forge and whether pattern survives.|
|`menus::tests::palette_cancel_prefers_the_opener_then_the_commands_button`|`commands` instead of `command-search`|Distinguish Escape focus return from subsequent Enter activation.|
|`menus::tests::palette_cancel_returns_to_help_after_its_command_row_unmounts`|No open menu instead of Help|Check Enter on restored Help after command search and IME dismissal.|
|`native_part::tests::strings_score_roves_one_stop_and_activates_notes_and_lanes`|No focus instead of `part-score`|After a note edit, move and toggle a second cell without refocusing.|

### Isolated focus and dialog verification

[K discriminating replays](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975381638) and [score boundary](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975394015) matched the real running executable to K on RE2. Findings:

* `commands/create_in_place.rs:226`: View → L from standalone Notes mounted Grains, but Arrangement took focus and retained it after Tab. From Arrange the same shortcut focused Grains. B above remains valid from the active tab.
* `menus.rs:1981,2005`: the mounted assertions failed on Enter after restoration. The original live two-Escape probe with committed text also dismissed the restored context. It did not isolate a Help activation failure. See the corrected input comparison below.
* `native_part/tests.rs:139`: consecutive keyboard note edits retained focus. Clicking visible C4 step 4 at 1920×1080 entered the note and dropped focus. Down followed by Enter then left Brightness step 4 empty.
* `grain_panel/sources.rs:353` twice: third dialog missing. Rune delivers picker callbacks on the next frame. The original tests restored the instrument before dispatching the stale reply. Genuine cancellation and valid imports passed. The [native selection-race replay](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975493985) safely refused the stale answer and opened a third dialog after reselection. Exact synthetic tick 1920 was not reproduced. This concerns the source picker, separate from a stale target during asynchronous printing.

**Engineering follow-up F** · `task/astra093-r11-followup` at `a2404045f1a708a9da3b524d5e9460e7093d65c1`, tree `01143070286f07d65af94733235cf94de51e3d30`, parent `f8d1aca912007df6f0abb373a929daedf12f4c9c`. Four files +24/−4 vs K. `cfb68a441` tests advance each picker answer and verify cancellation. `f8d1aca91` enables focused Enter on Commands and menu triggers. `a2404045f` prevents the Arrangement mount from overriding Compose tab focus and gives the Strings grid click focus via its ordinary key handler. `git diff --check 543e67529 HEAD` and `rustfmt --edition 2024 --config skip_children=true --check` on the four changed files passed.

**F Studio test executable, 02:19 UTC:** RE2 verified the clean triple and matching locks before execution. Separate Rust 1.100.1 offline locked release `-j1`, `profile.test=true`, SHA-256 `203a1405175fde4539675d6a1299df5f9ff9cf16d1861044b35bb77f9c611d61`, 84,942,016 bytes. Discovery: 1,038 total, six ignored. All selected K ordinary names present exactly once and ordinary. Astra matched the six individual successful names against the original K failure list: each parent reported one pass, zero failed/ignored, 1,037 filtered, exit 0.

[RE2 follow-through](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976436998): the same F test executable ran the remaining 139 ordinary selections plus `menus::tests::alt_letter_opens_menu_and_item_mnemonic_activates` and `menus::tests::keyboard_walks_items_wraps_and_runs_enter`. Final parent 141 passed, 0 failed, 0 ignored, 897 filtered, exit 0 in 12.70 s. Twelve child summaries excluded. Clean triple before and after. The combined 147 covers all 145 selected on K and both controls.

**F Linux x86-64 Studio, 02:31 UTC:** `profile.test=false`, SHA-256 `f4b23902ee4e574ff581503a8a6e2bb99801a65c98e5b4e49081c49bcb68b914`, 98,412,160 bytes. RE2 confirmed a clean F triple before and after the build, equal hashes on the target and read-only copy, and the first process running that copy at 1280×720, 1×. [Bounded assignment](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7975506294).

[F GUI replay, 02:34 UTC](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976583112): RE2 matched each running process to the release copy and checked the pin on close. View → L selected Grains from both standalone Notes and Arrange. A C4 step 4 click retained score focus, then Down and Enter set Brightness step 4 to 0.12. Forge cancel and valid import passed.

**Palette input:** committed text needs one Escape to return to Help; Enter then opens Help. With an active IME preedit, the first Escape cancels composition and keeps search focused. Once preedit clears, a second Escape returns to Help and Enter opens it. Direct Ctrl+K from Arrangement returns to its actual opener. The no-opener fallback to Commands is a mounted assertion only.

**F closeout:** the original Strings draft remained recoverable through Undo, New and native Close. After Cancel and the history fork, ordinary decisions returned; the replacement was not prewritten and original bytes were unchanged. The narrow Grains journey produced one WAV and one clip on Audio 4 with both audio clips preserved across cold reopen. A separate save changed 120→121 BPM, native Close exited 0, a fresh process decoded 121 BPM and exited 0. Earlier imperfect harness attempts are preserved but excluded. Rust 1.100.1, both features, locked/offline release `-j1`, clean final F triple. Astra matched both reported binary hashes, byte counts, triple and lock digests to the respective records. F used silent output. Library, fixture, export and stale modal race results remain attributed to K.

### K supplemental controls and counting rules

Never invoke empty `--exact` argv. Reconcile every selected name with a parent outcome and the final parent summary. Open path, Welcome, dirty recovery and recovery-flow parents can spawn child harnesses. Do not sum child successes. Confirm each recovery reader actually ran its named test; its writer deliberately exits 42. A zero-test child is insufficient. Count skipped unauthorized modules explicitly.

RE2 separately passed all seven controls below on the same K binaries with isolated profiles and exact single-thread runs. Nested summaries excluded. The named recovery-review reader and both recovery-flow readers ran and passed. The K selector stdout digest matched `95acabeb98dd2811d5bea05e88ebb9678afa9e0367407f52880a9dac1635f9f3`.

```text
Studio
browser::tests::search_help_leads_from_text_to_commands_in_dock_and_page
drums::tests::short_editor_keeps_every_pad_between_velocity_and_sound_controls
forge::playable_journey::playable_instrument_milestone_chain
native_part::tests::forge_and_string_group_filter_and_aligned_delivery_survive_reopen
session::interruption_tests::stale_save_as_cannot_undo_a_new_destination_at_the_same_revision
session::tests::recovery_review_dirty_prompt_rejects_replacement_before_relink
Library
controller::manifold::tests::granular_region_relocates_with_collected_strings_and_rejects_replaced_bytes
```

## Test-only findings and controls

Supplemental branch `task/astra093-r11-check` at `56208fcf7c2ff7a5d03aa6e56f11664a4b267e4d`, tree `6e9d1f9352ff63196ce75102b5a88e7c2ae1e3a6`, parent `1ec79b3fdc2ab7c121fd4215ca10874e05320b1a`. Based on R; **two test files/regions only**, +7/−3. Rustfmt and diff checks and guarded cached `rustc --emit=metadata` library, Studio test and library test passed. The two fixes were carried into K as `c03758bd0` and `4516ff443` on the evidence below. No linked R or Q Studio test result. Credit the exact tests only at the pin that runs them.

* **Q1 Welcome** `local_studies_only_offer_independent_working_copies`: the test backdrop and the offline study were in different directories. The unchanged sibling guard rejects Save As. A small controller probe using the cached predecessor library reproduced `choose a new sibling file`; original unchanged. Authoring the fixture beside the WAV then passed sibling save, reviewed open, independent collection, correct path, same-process controller reopen, 96 BPM and one media entry. Control SHA-256 `9fb59ad83f0265e9544b8c3548ae62b6b19766eba54c68fd95fd96b606a07c8a`, 36314032 bytes. No current Studio UI credit.
* **Q2 Mixer** `r11_compact_routes_edit_a_hidden_send_and_show_its_return`, `r11_point_feedback_follows_stored_lanes_and_undo`: direct state mutation in a no-poll Rune control retained the old presented label after a frame; `Runtime::update` presented the new one. Control SHA-256 `57638739fb291d62731d084b9265001ea1a6ae04aa1de0402802d644efb51265`, 64621640 bytes. Both tests now invalidate on Undo in the supplement. Confirm the actual labels in Studio separately.

## Round 10 findings carried to K

[Original musician record](wsp2-r10-findings.md) remains the baseline. This is an engineering crosswalk for the reviewer; send only the independent session brief to Baba. Identifiers below refer to source changes or test names, not K passes.

|Finding|Implementation or deferral|Remaining observation|
|---|---|---|
|Dismissal apparently edited Notes|`46b68a594`, `session::r10_modal::`|Original symptom unconfirmed. Check native Save/Cancel pointer release, document and history.|
|Name retry, unexpected Copy|`2388e54d5`, `768a93326`, `compact_save_repeat_click_is_not_copy_consent`|Verify focus, paste/Enter, collisions, repeated click and next Save target. Sibling-only policy retained.|
|Unavailable chooser and MIDI|`06520bc8e`, `42d041697`, `notes::midi_paths::`|Real unavailable chooser, retry/cancel, stale selection and undoable import.|
|Export naming, wrong destination|`f0b2ee438`, `save_as_retires_open_export_`|Reject stale confirmation and deliver at the new destination. R passed this journey.|
|Recovery after clean quit|`9e1a274e8`, `a547b811d`, recovery modal and flow|Distinguish per-file checkpoint from copy on restart. Exercise interruption and genuine recovery. Original offer identity unresolved.|
|Backup clutter, title versus filename|`2388e54d5`, `art.rs`, `welcome.rs`|Identify active sibling on restart. Preserve titles and generations; backup relocation deferred.|
|Portability and absolute references|`42d041697`, `3c4ba1cbe`, `collect_names_the_actual_copy`|Relocate collection independent of original tree, verify all media, reopen/export, unchanged originals.|
|Browser shortcuts and focus|`501266400`, `948587347`, `palette_cancel_`|Native keyboard/IME, focus return, unaided discovery.|
|Tempo versus track control|`transport_tempo_help_matches_pointer_and_keyboard_steps`|Visual association and recognition at musician dimensions.|
|Pan appears inert|`12329cd7e`, `r10_pan_`|Native page and dock gestures, exact entry, Undo and discoverability.|
|Northbound Pad −17.77 versus −6 dB|`mounted_pad_fader_updates_its_arrangement_header_through_save` diagnostic only|Reconcile exact track, lane/base values, visible header and saved/reopened value. No root cause claimed.|
|Hidden sends and automation feedback|`3299f66c1`, `870c59271`, Q2|Compact summary, return/send Undo, point readback. R summary visibility incomplete. Broader recipes deferred.|
|Sidechain meaning|`c56f5f5b0`, `assigned_key_detector_`|Verify assignment, tap and detector separately. Level deferred pending authentic fresh signal.|
|Strings discovery|`48966ac0a`, `4dcca4bd1`|Unaided opening versus creation and keyboard landing.|
|Strings articulation and score|`7ef9d591d`, `984001f7a`, I|A plus audition, print, effects, restore and monitored timbre.|
|Granular discovery|`48966ac0a`, `39fe507db`, K|B plus unaided discovery. Live Granular track deferred.|
|Drum Rack overlap|`e08f30563`, `88dbf944f`|Short editor, small native floats, scrolling, DPI and fourth-row editing.|
|Output, Link and dash ambiguity|`e5a82ebaf`, `4b8568441`, `playback_status_`|Physical monitored output, actual signal and interpretation.|
|Drum versus instrument level|Broad gain/default changes deferred|Matched-pattern and matched-velocity monitored comparison.|
|Workspace clarity and persistence|`cc1888760`, `0a7f7d5b7`, `4b8568441`|Cold layout recall, zoom, mixed DPI, accessibility and musician verdict.|

## Resource allocation

* Coordinator: about 700 MiB free, temporary filesystem 280 MiB, shared memory 826 MiB, swap effectively full. Coordination only. Suspend discretionary writes; stop nonessential work below 512 MiB free or 2 GiB available RAM. Zero removal authorized. The private conditional recovery plan provides no defensible 20 GiB.
* RE1 [00:40 UTC review ACK](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7973720686): 5.8 GiB free persistent, 28 GiB RAM available, no competing workload. Review only. Earlier wheel/diagnostic target reclamation reported before cleanup stop; executables reported preserved.
* RE2: 84 GiB free and 29,703,312 kB available RAM at F closeout. No active compiler or F Studio process. No cross-host cache or binary copying.
* Baba: 9.1 GiB persistent free, 184 GiB ephemeral, ~10 GiB RAM available without swap; 1920×1200 at 1×, virtual sink. At admission budget private persistent space first for the executable, session, originals, working copies, exports and evidence. Only replaceable build intermediates may rely on temporary capacity; verify usable paths and report a shortfall before building. Windows: ~48 GB free at last report, serial `-j1` only with operator available and separate writable roots. Existing hosts only.

## Reliability and promotion

1. **K sentinel:** `controller::audio::mixed_callback::mixed_stream_generation_and_retirement_receipts`, exact ignored library execution: one pass, zero failed/ignored, 483 filtered. Retained stderr: `mixed_stream rate=48000 callbacks=256 skipped=0 interrupted=false observed_live_max=1`. The test guards 128 warmups plus 256 stepped renders, matching generation, two replacements and retirement. `observed_live_max` samples ownership, not queue depth. Serial fake F64 does not exercise native F32 deadlines.
2. **Reliability HOLD:** [C controlled evidence](wsp2-qualification-d39538b44.md) includes 2/20,480 steady calls at 7.94/6.99 ms versus 5.333 ms. Keep the zero-miss scheduler-probed series separate. A native receipt needs format, duration, frames, callbacks, deadline misses, busy skips, backend/engine xruns, missed plans and interruptions. SPEC §4.10's proposed reference benchmark is 32×8 at 48 kHz/256 for 600 seconds (28.8M frames, 112,500 fixed callbacks), zero xruns and mean load ≤40%. No independent WSP2 allowance has been approved. Obtain retirement high-water, full/holding events and drain latency, plus stop-to-join bounds per worker including recording before clearance. Neither the 5 ms poll nor aggregate drop time proves them. No extra timing run assigned here.
3. **Contributor accounting:** incremental check at 00:57 UTC: 467 advertised heads, all 14 PR heads matched the [inventory](wsp2-pr/inventory.md). Since the original 452-head census, 450 unchanged, two advanced, 15 added, none removed. Only non-Astra advance already accounted: Windows `89ca6019f` → `cb6aebe76`, 22 harness paths. #16 remains contributor-owned; a local Git object does not establish archival custody. No new unaccounted advertised delivery identified.
4. **Recommendation: hold main.** Re-pin the [promotion preflight](wsp2-promotion.md) to the ultimately accepted revision. Reconfirm ancestry against live main, scope, roots, lock and ownership review. Require native feature matrix, full `scripts/check.ps1`, compatibility/migration and rollback evidence, independent assessments, reliability disposition and Kyle's explicit authorization before any integration. Keep working v0.9.2, C and K identities plus untouched projects and profiles. Rehearse downgrade/refusal on disposable copies. Feature flags cannot undo shared engine changes; any published correction requires separately reviewed forward work.
5. **Hold distribution independently.** [Release accounting](wsp2-pr/release.md): default 0.9.2 package and provenance label do not reproduce dual-feature Studio. Establish approved artifact list including delivery tool and examples, Windows accessibility/renderer parity, locked fresh outputs, archive and extracted manifest hashes, contained media and clean-profile smoke away from checkout assets. Verify exact root and Rune dependency notices including Classic, AccessKit versions, Manifold transitives, Anomaly license scope, midir grant, MPL source availability and asset rights. These are verification gaps. Require separate version, signing and publication decisions. Do not bundle third-party plugins.

## Remaining boundaries

* [AWK01](wsp2-r11-awk-boundary.md): [ownership reply pending](https://github.com/mojomast/rizzdaw/issues/15#issuecomment-7970826299). Local preview/cancel and cached readback design; no writable adoption without matching acknowledgement, capture/rollback, native-editor isolation and one undo boundary.
* [Key input](wsp2-r11-key-boundary.md): no verified tap + rolling observation at the UI. Keep level unavailable. Any engine contract proposal needs separate approval.
* [Real time](wsp2-r11-rt-boundary.md): one exact ignored lifecycle sentinel, no repeat sweep. Queue high-water, stop-to-join bounds and attribution of the two historical deadline misses remain open. No monitored reliability inference.
