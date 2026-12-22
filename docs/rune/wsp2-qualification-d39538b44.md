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
| Independent affected coverage | RE1 | PASS within scope below | [Admission](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967199588) · [results](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967432530). Exact identities and remaining routing, RT, meter and fault-injection scope to reconcile. Historical 396 transaction closed. |
| Repeat Tidemarks delivery | RE1 | PASS | Same-pin repeated delivery reported successful. |
| Interactive Tidemarks | RE1 | NOT RUN | Independent editable backing, real edit, undo/redo/save/cold reopen, original digest and measured edit outstanding. |
| Timing and resources | RE1 | BLOCKED | [Protocol](rw26-callback.md). Previous misses include above-budget CPU observations. Require corrected-pin phase timing and actual sustained-open/idle/playing RSS. Bound contention, retirement and shutdown or explicitly document unresolved risk for owner disposition. |
| Strict journey | RE2 | NOT RUN | [Assigned](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967181816), admission unconfirmed. Interrupted recovery and genuinely live distinct reopen through delivery, rejected then valid edits, Grains gate/signal/cue/meter/retrigger/release/print and Northbound same-source 127/512. |
| Windows native | Windows Integrator | BLOCKED | [Custody, card and assignment](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7967181879). Isolated -j1 builds, genuine default endpoint, operator-coordinated local mic take/commit/play/reopen, [installed VST3](installed-vst3.md), automation, Mixer, workspace, UIA actions, physical keyboard, floats and DPI, transport readout vs pixels, recovery, relocation and export. |
| Physical MIDI / installed CLAP | Windows Integrator | DEFERRED WITH REASON | Unavailable on laptop. |
| Supervised first play | Kyle + Windows Integrator | BLOCKED | Earlier `0c8c38715` launch folder and playback reported. Need exact local card/command, fresh collected Tidemarks with intact independent media, editable blank Forge, note change, undo/redo, save and cold reopen. No packaging prerequisite. |
| Monitored musical acceptance | Kyle | NOT RUN | Listen, make and reopen music on identified build. No inference from loopback or null device. |
| Round 10 | Baba | NOT RUN | **Authorized and [dispatched](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7967667620)** in parallel; awaiting acknowledgement. Genuine C, fresh profile, unaided cold launch and hands-on blank arrangement before [independent project copies](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7967680266). Preserve R9 scoring basis; subjective audio requires real monitoring. |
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

[RE1 first measurements](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967744527) · [reconciliation request](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967756881). Serial after compilation, possible residual host load. Deadline boundary test passed. Scripted p50/p95/p99 in µs at 48 kHz:

| Frames | Distribution | Reported misses | Worst reported miss |
|---|---|---:|---|
| 64 | 45/70/115 | 2 | 10.7 ms |
| 128 | 89/131/191 | 0 | — |
| 256 | 177/286/336 | 0 | — |
| 512 | 355/720/1430 | 2 | 61.2 ms, block 837 |

Ordinary 256 ×5: 19 strict misses outside edge blocks, status counts match. Repeat 1 scripted 8 (max 17.47 ms), repeat 2 loop 10 (240/842/2522/10385 µs p50/95/99/max), repeat 5 scripted 1; none adjacent. Sweep A 512 block 837 was 61.157 ms, five blocks after monitor panic, no heap calls or scheduler data. This phase had two status xruns, normal swaps/drops and meter coverage. Probed ×5 zero misses, p50 178–179 µs, 4096 pairs but CPU advanced on 851–863 per phase. Guarded heap calls zero, scripted 32 swaps/32 drops, retained after shutdown zero. Fixture drops 0.33–5.28 ms ordinary, 1.05–5.03 ms probed. No worker join bound inferred. One sweep and no controlled load at this snapshot. Do not copy prior load or RSS numbers to C.

**Reliability unresolved.** Compare the second quiet sweep and miss diagnostics first. CPU advances outside the wall bracket and batched accounting on the previous pin cannot identify DSP cost. If misses recur, smallest diagnostic-only counter pair is per-thread CPU time tightly bracketing render with an uninstrumented control. Correlate low-CPU events with scheduler switches and busy-slot skips; compare event indices with plan generations, queue depth and collection. Use synthetic withheld-drain tests for high-water and explicit empty/populated collector stop-to-join measurements for teardown. Sample sustained Studio RSS/private dirty after warmup, idle, play, repeated edits and drain on the same PID. No causal conclusion from host load or an allocation-free run alone.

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

### Windows custody and transport

[Isolated local-only receipt tool](https://github.com/mojomast/rizzdaw/tree/c44de931753ca3e5d060b0683a6021fad8302d8e/harness/man-windows) `c44de9317` from C: `python3 -B harness/man-windows/test_custody.py -q` 6/6 synthetic controls on Linux and non-Windows entry refused. This separate harness cannot protect legacy scripts. Require explicit stop acknowledgement, private local storage, successful Windows synthetic check and clean pre/post status before any Studio work. Microphone remains paused until deliberate operator start. No legacy automated captures or uploads.

`studio/art.rs:817–821` reserves the box with placeholder `001.1` and binds live text. `bin/studio.rs:1013–1052` sets cursor and readout from the same tick and requests follow-up wakes at 16 or 24 ms during playback. On the visible main window compare advancing playhead, actual glyphs, keyed `transport-position` text and meter over several beats, seek, pause and resume; distinguish the static dock example. Keep all observations local. Source inspection alone cannot establish native repaint failure.
