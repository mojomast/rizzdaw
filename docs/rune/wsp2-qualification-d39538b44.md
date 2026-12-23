# WSP2 · Forge integrity correction · HOLD

22 Dec 2026. [Integration](wsp2-integration.md) · [owner session](wsp2-owner-session.md) · [promotion plan](wsp2-promotion.md) · [previous evidence](wsp2-qualification-5f112d239.md). The build input is this triple, never a moving branch or a later documentation revision:

| Identity | Git object |
|---|---|
| Commit | `d39538b44cc913beba730eb5e9d3db0e0bec5e92` |
| Tree | `bf99cd543bd4fa8ef0ec8b2ed9c0e0268b195c52` |
| Parent | `8fb07a548c3dda8434db9fbbf4a48df0dbf99487` |

Before and after each stage, from the actual build/test cwd, check `git rev-parse HEAD HEAD^{tree} HEAD^` and `git status --porcelain -uno`. Use Rust 1.100.1, locked dependencies, `workspace-experimental,manifold-experimental`, reference renderer and Windows accessibility. Record SHA-256 and byte size of the selected Cargo artifact, `profile.test=false` for genuine programs. Retain prior evidence privately on each host, use new output locations and provide sanitized results only. Zero discovery is void.

## Decisions and assignments

| Gate | Owner | Result | Evidence or remaining requirement |
|---|---|---|---|
| Source | Astra | PASS | [Delivery boundaries](wsp2-deliveries.md); M→C 0/562. Both lock blobs unchanged. No Windows harness imported. |
| Local Forge regressions | Astra | PASS | Three targeted red/green checks below. Direct rustc only. |
| Staccato fixture on C | Astra / RE1 | FAIL | Invalid Classic tone fixture independently reproduced. Isolated correction 14/14 PASS on its own revision. |
| Cross-PR omissions | Astra | FAIL on C behavior | [Test-only children](wsp2-pr/corrections.md) reproduce dropped fractional Forge choice input, missed pending layout on immediate Quit and reversed release junction. Separate corrected branches 5/5, 4/4 and 1/1 local test-runtime checks. None included in C. |
| Independent affected coverage | RE1 | PASS within scope below | [Admission](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967199588) · [results](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967432530) · [closeout](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7968375228): original release lib test `controller::forge::freeze_probe:: --ignored --test-threads=1` 3/3; root locked release `rizz-persist` fault injection 83 passed across 12 test binaries. Historical 396 transaction closed. |
| Routing / meter filters | RE1 | PASS within scope | [Preserved C](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7969450519): routing lib 9/9, Studio 14/14; meter lib 2/2, Studio 6/6. |
| Root RT / key meter | RE1 | PASS within scope | [Fresh guarded C run](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7972310493), clean before/after, `cargo test -j1 --locked --release -p rizz-engine --test rt_safety --test key_meter -- --test-threads=1`, exit 0. `rt_safety` 19/19, SHA-256 `434a27f5677236efb29ad1b9c8f87c97ede3d42ca47f93462315c942e72624f8` 41814696 B; `key_meter` 1/1, SHA-256 `82fbf49a1695c2306bb7084def4d0355cbf1a166c3894f1a29d754554adce4f5` 41233720 B. |
| Root RT / key meter custody · 2026-12-23 | RE1 | **Original executables unavailable** | RE1 reported the preservation copy failed and the only two binaries were lost when the build target was removed. The results, logs and recorded identities above remain historical evidence. Byte-for-byte reproduction has not been established. Record any later rebuild separately. |
| Repeat Tidemarks delivery | RE1 | PASS | Same-pin repeated delivery reported successful. |
| Interactive Tidemarks | RE1 | PASS within scope | [Genuine Studio](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7968375228), sibling project with non-silent imported media, original reported untouched. Clip gain 0→−1 dB, key 61 velocity 66→76 undo/redo, semitone drag undone, Save → exit 0 → fresh profile reopen, 7 tracks/30 clips and exact edits confirmed. Insertion inconclusive; no evidence for relocation of all backing files or listening. |
| Timing and resources | RE1 | BLOCKED | [Protocol](rw26-callback.md). Two sweeps and RSS reported. Bound contention, retirement and shutdown or explicitly document unresolved risk for owner disposition. |
| Strict journey | RE2 | PASS within scope | [C admitted](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7969919572) · [independent C receipt](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7971212876). Interrupted recovery and genuine live distinct reopen through delivery, rejected then valid edits, Grains and Northbound same-source 127/512. See below. |
| Windows native | Windows Integrator | PASS for synthetic custody | [Clean pre/post](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7969916771), private destination, C release build reported. Remaining: artifact identity, operator-coordinated local mic take/commit/play/reopen, [installed VST3](installed-vst3.md), automation, Mixer, workspace, UIA, physical keyboard, floats and DPI, recovery, relocation and export. |
| Physical MIDI / installed CLAP | Windows Integrator | DEFERRED WITH REASON | Unavailable on laptop. |
| First-play setup | Windows Integrator | PASS within reported scope | [Local launch card tested](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7970075720), independent Tidemarks, intact reference, advancing transport/meter, note/undo/redo/save/cold reopen and blank Forge prepared. Note saved in document; restored rectangle not yet visually confirmed. |
| Monitored musical acceptance | Kyle | NOT RUN | Listen, make and reopen music on identified build. No inference from loopback or null device. |
| Round 10 | Baba | FAIL daily-driver acceptance | [Independent final](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7970052967) core 77.5, workspace 67.5. [Findings](wsp2-r10-findings.md) and [corrective work](wsp2-r10-execution.md). Listening unassessed. |
| Drum Rack compact editor | Astra | FAIL on C behavior | Fourth cell collapsed in short bottom editor. Isolated `a353f3d68` 8/8 local; independent qualification requested. |
| Repository gates | Astra / RE1 / Windows | NOT RUN | [Commands](wsp2-promotion.md): feature matrix and regression suites on capable Linux host, Windows full `scripts/check.ps1`, guarded source review, legacy project and migration checks. |
| Main | Astra + Kyle | BLOCKED | Exact C review, accepted results and scope, rollback assets, exclusive window, explicit main approval. |
| Distribution | Kyle | BLOCKED | Separate rights, notices, version, feature-specific packaging, signing, platform and release authorization. |

## Independent corrected-source receipts

[RE1 core](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967432530): exact guarded locked release, Notes 17/17 including all three correction tests, Arrange 12/12, Stretch 3/3, Forge editor 63 passed + 1 ignored (`forge_fixture`, regeneration utility), controls 3/3, persist 4/4, Save 33/33, recovery 28/28, Arrangement 12/12. Do not sum overlapping filters or count the ignored utility. Ordinary note paste, batch and quantize exacts do not establish reverse or inter-track moves. `rune_delivery` SHA-256 `a2c60aad6e5398e19dbb1bfc3e953c37c9157c9a0adefcd13e7d0e9035a48f9d`, 14928720 B. Full Studio, CLI, lib and Studio-test hashes/bytes not supplied in that comment. Unit recovery is not the interrupted journey.

[Reconciled identities](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967785069), all RE1 C:

| Program | SHA-256 | Bytes |
|---|---|---:|
| Studio | `610aa4fca8df17a77fdc14c51605f2f5d89ea8de00aa7bd367a9abd90319b19a` | 97971824 |
| CLI | `53a1189116a0dd970dae258bc7140b4a04bf0c1eb0674b14cc402e1b8b8320a7` | 74624456 |
| Rune lib test | `ebf6f0d9b4429c8b9a901fd37c92dc0f7fb7a3b3fba88ae3ba2c16aac1ee34f1` | 27766720 |
| Studio test | `4da4af1eb326db674ff1495445b7c8a9efaa82e34d01e6d2fa5839224b9b2cc1` | 83991704 |

Additional guarded Astra direct controller probe `29f5fdc695ea587377437bad15fd9efce97b3995ca6964127209775f8255ddec` (58298776 B) on C using cached dependencies. Same-duration reverse refused on enabled and disabled retained wrappers; PCM, directory entry count, document and undo/redo depth unchanged. Save/reopen warning-free with same slot state, wrapper, media and retained MIDI source IDs. Initial probe tried to inspect disabled MIDI directly and stopped at expected refusal. Corrected probe verified refusal, then re-enabled before source inspection. Cross-track muted single and batch moves refused with identical document and intact redo; neutral moves accepted, batch IDs present on reopen. These are local controller results only.

### Timing and memory

[RE1 controlled pair](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7969450519), verification-only C lib test `710b370ea2c1a3e036dd718d24f5d79aacf6b41b43efb53c4ce20112006141b3`, 27767600 B, separate target, stable across runs. Two spinning workers, residual post-build load falling, no concurrent build. Ordinary 256×5: two loop misses, repeat 3 blocks 1647/1682, 7.94/6.99 ms against 5.33 ms; loop p50 167–176 µs and p99 ≤488 µs, zero heap calls on misses, status agreed. Probed ×5: no misses, 4096/4096 pairs per phase, max wall 3.57 ms. No per-miss CPU correlation, no causal attribution. Scripted swaps/drops 32/32. Busy-slot skips, queue maximum, per-block generation and stop-to-join remain unavailable. No more timing runs scheduled; open risk requires a decision before promotion.

[RE1 first measurements](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967744527) · [reconciliation request](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967756881). Serial after compilation, possible residual host load. Deadline boundary test passed. Scripted p50/p95/p99 in µs at 48 kHz:

| Frames | Distribution | Reported misses | Worst reported miss |
|---|---|---:|---|
| 64 | 45/70/115 | 2 | 10.7 ms |
| 128 | 89/131/191 | 0 | — |
| 256 | 177/286/336 | 0 | — |
| 512 | 355/720/1430 | 2 | 61.2 ms, block 837 |

Ordinary 256 ×5: 19 strict misses outside edge blocks, status counts match. Repeat 1 scripted 8 (max 17.47 ms), repeat 2 loop 10 (240/842/2522/10385 µs p50/95/99/max), repeat 5 scripted 1; none adjacent. Sweep A 512 block 837 was 61.157 ms, five blocks after monitor panic, no heap calls or scheduler data. This phase had two status xruns, normal swaps/drops and meter coverage. Probed ×5 zero misses, p50 178–179 µs, 4096 pairs but CPU advanced on 851–863 per phase. Guarded heap calls zero, scripted 32 swaps/32 drops, retained after shutdown zero. Fixture drops 0.33–5.28 ms ordinary, 1.05–5.03 ms probed. No worker join bound inferred. One sweep and no controlled load at this snapshot. Do not copy prior load or RSS numbers to C.

**Reliability unresolved.** [Phase reconciliation](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7968599173): A adds three 64-frame loop misses to the four scripted above, seven total. Quiet B on the same binary: zero loop, one scripted miss, 256 block 278 at 6.97 vs 5.33 ms. Status agrees; first report gives 177 µs median at 256, later summary ~178. No causal conclusion from host load, batched CPU accounting or zero guarded allocations. [Separate bounded diagnostic](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7968555893) acknowledged. Distinguish scheduler sampling from tightly bracketed CPU time, queue high-water from snapshots, and worker join from fixture drop.

[Two-second RSS samples](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7968375228): plateau ~384.5 MB by 24 s, 194.7 s idle +108 kB, 106.7 s play median 394.6 vs idle 384.8 MB, transient 410 MB. Edited/saved 184.3 s up to 466.7 MB, then down to 424.4 MB during 81.5 s idle. Corrected phase labels; no monotonic idle/play growth observed, residual after edits unresolved. Exits 76/67 ms; no teardown sample, private-dirty or repeated-cycle bound.

## Why a correction was necessary

- At `5f112d239` a guarded controller probe (`6a4b572445e52b8cff7debe933e4562df556b2c9e2e95c3b9689e9e59afadcb2`, 58977216 B) verified Save/reopen, then accepted 1.5× Stretch of a retained Forge wrapper with slot enabled and disabled. Both Save attempts failed serialization. Pasting ordinary audio on a direct Forge track failed normally while enabled but succeeded then broke Save when disabled. Undo restored Save/reopen. Assigning Floor Pillow to −∞ MIDI changed export left peak from 0 to 0.039167687, retained −∞ and refused reset.
- `8fb07a548`: three exact assertions failed, exit 101. Test executable `9fb935a218c691058083190312996474c135ad22d03e39a2bcb4d679a08c81b6`, 80371152 B. `d39538b44`: all three passed, 479 filtered, `c42138b0680908bdfadfe5cf32e90a0ba4d2337cfa329aacc0d1a54689868e20`, 80374520 B. Direct `rustc --edition=2024 -Cdebuginfo=0 --test --crate-name rizzdaw_rune experimental/rune/src/lib.rs` with both feature cfgs and cached Cargo fingerprint externs. `--exact --test-threads=1` with `controller::notes::tests::{disabled_live_forge_refuses_audio_before_history,live_forge_assignment_cannot_unmute_a_clip,tempo_cannot_invalidate_a_verified_retained_forge_print}` expanded as separate names.
- Stretch now rejects Forge backing before media generation. Disabled direct MIDI takes the same in-memory check as persistence before host changes. Incoming MIDI with non-unity gain or fades is refused on assignment and direct paste/cross-track move. Existing documents are not rewritten. No renderer, DSP, plugin, scheduling, lockfile, version or protected-root changes.
- Same binary serial union `controller::{arrange,notes,forge,stretch,collect,recovery,tests}::`: initial 90 s harness timeout void. Unbounded run 128 passed/2 failed/3 ignored, 349 filtered. Demo budget lacked sparse checkout media; after adding tracked `examples/showcase` only in this isolated checkout exact retest 1/1. Staccato fixture disposition below. `--list --ignored` identifies three `controller::forge::freeze_probe::` checks: direct freeze shadow, archive reopen and collected thaw. These require serialized release execution, NOT RUN in the local direct control.
- `git diff --check` and protected-root diff from M clean, changed Rust files passed `rustfmt --edition 2024 --config skip_children=true --check`. Full independent repository and Windows gates outstanding.

### Test-only discrepancy

[Independent Cargo failure on C](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967432530), exit 101. [Independent isolated success](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967744527): `784e97bfa`, lib test `1d421b3ffe3241a5c6fc5c0dc729f376653904f61b2b3c86c128df0586b9ad6a`, 14/14 group including exact 1/1. Fixture diagnosis closed. No promotion or substitution for C.

The cached engine (`592dad75d3854a929f905d79e84329b31fabae903727a968adaf4eba752e3285`) accepts a default pattern and rejects the fixture's Silk + attack 137 with `Invalid synth patch`. The pinned `crates/rizz-engine/src/inspire.rs` defines Silk as a Classic tone with `patch: None`; the decoder requires a patch-bearing preset for object-form edits. This fails before the staccato operation. No production decoder change indicated.

Isolated `784e97bfa91a2728c92beabf47c5cef5d70e8ccf`, tree `97a78decf5a5b309a721e9510c890c1db0925124`, parent `6fb0e2832e5177fe014169c7e5422dd2c9ec4134`: changed only `#[cfg(test)]` fixture selection to require a patch-capable tone with a different default attack. Original sparse edit and assertions retained. Same cached externs and guards, test executable `d74f0081696b8dc21224f31b85fee6632445903b288d7b47bce6898a65bedfa2` (80398952 B), `--test-threads=1 controller::notes::group_tests::` 14 passed, 0 failed, 468 filtered. This is a separate harness result; C still contains the invalid fixture. Resolve the test gate and verify any changed promotion target before integration.

### RE2 C closeout · 2026-12-22 23:07 UTC

[RW27 independent receipt](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7971212876). Exact C triple and final tracked clean reported, Linux Rust 1.100.1 locked feature pair. The genuine application stayed live through reopened delivery after forced interruption and checkpoint recovery. Recovered file matched the checkpoint, validated and preserved the expected notes, mix and pan points. Master and two stems each stereo PCM24 48 kHz, 768000 frames (16 s), no invalid or clipped samples. Muted/stopped silence, positive playback and pan reversal were measured virtually. No monitored listening or physical latency claim.

* Retained-print delete, move and gain edits rejected; separate live note, undo, redo, save and cold reopen passed. Hidden retained score edits covered by controller only (3/3 focused of 482 discovered).
* Studio 955 discovered. Grains instrument 24/24; five mounted repeats reported median 76.666 ms first cue and 451.548 ms automatic release after press. Separate stable native matrix 34/34 (2 print, 6 parity, 15 sends, 11 routing). First copy-race run invalidated. Genuine scripted Strings and Grains printed non-silent, unclipped audio.
* Northbound Static same project debug/release × 127/512 all byte-identical, SHA-256 `0235dcffa297151fdb61484796f31debf254bb49f5415fb835a93e7fe9a3c46b`, 23783292 bytes.

| RE2 C artifact | SHA-256 | Bytes |
|---|---|---:|
|Studio release|`99d9e6841275bffa50504f3b32e212e7a1cde3e7e8d11adc74b7916581f890cf`|98012528|
|Studio tests|`f9f4794824c3cd60fc9eea095d96e0ac0bba369d8c540ca94f88a75be8011e9c`|84041288|
|Rune lib tests|`02a17a03b021e6f1a2527f6ee2bcaecba9d7cae656ddffc05b6ca384b3ae6ceb`|27766472|
|CLI debug|`93ee0512b91e223207fd8c31516884c7117afc4f6058afc817345ac8b7c0595f`|185123792|
|CLI release|`7c975b6bb4f47c7e4746c06bffd7a3dd0be1162e1171ee2d8cb021dbbadb2f69`|74651376|

### Windows custody and transport

[Stop acknowledged](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7967957469), no writers reported. The operator's category review is self-reported. Historical text contained paths/identifiers. [Native synthetic verdict and clean status requested](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7968547194); do not infer them from acknowledgement.

[Isolated local-only receipt tool](https://github.com/mojomast/rizzdaw/tree/c44de931753ca3e5d060b0683a6021fad8302d8e/harness/man-windows) `c44de9317` from C: `python3 -B harness/man-windows/test_custody.py -q` 6/6 synthetic controls on Linux and non-Windows entry refused. This separate harness cannot protect legacy scripts. Require explicit stop acknowledgement, private local storage, successful Windows synthetic check and clean pre/post status before any Studio work. Microphone remains paused until deliberate operator start. No legacy automated captures or uploads.

`studio/art.rs:817–821` reserves the box with placeholder `001.1` and binds live text. `bin/studio.rs:1013–1052` sets cursor and readout from the same tick and requests follow-up wakes at 16 or 24 ms during playback. On the visible main window compare advancing playhead, actual glyphs, keyed `transport-position` text and meter over several beats, seek, pause and resume; distinguish the static dock example. Keep all observations local. Source inspection alone cannot establish native repaint failure.
