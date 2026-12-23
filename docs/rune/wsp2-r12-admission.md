# CP4 independent qualification and admission

## Compilation stop and successor tracking

**Do not launch the Windows instructions below.** The pinned intake failed coordinator compilation. The independent builds are [RE1 on CP4](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7994341353) and [RE2 on CP3c](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7994243451). Keep both original runs and report their own results. The [CP2 chronology](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7994309548) confirms printed audio and the edited clip survived reopening. In-panel chooser failure, late syntax guidance and lack of persistent phrase state were observed. No monitored listening result.

Coordinator: separate clean checkout and persistent target, single-job locked offline Rust 1.100.1, no incremental compilation, paired features, 8 GiB minimum reserve during execution and 40-minute stage limit. Before and after each stage check the exact head/tree/parent, clean checkout and lock digests below. Preserve numbered runs and transcripts outside the build target.

`cargo +1.100.1 check --tests --manifest-path experimental/rune/Cargo.toml --locked --offline -j1 --features workspace-experimental,manifold-experimental --message-format=json --lib --bin studio`

|Revision|Result and disposition|
|---|---|
|`70ed83ca6`|Exit 101. E0277 at `studio/plugins.rs:265,364`: Rune Rescan and Retry handlers omitted explicit `&mut Tx`. Cargo JSON SHA-256 `198ec679f83e604266501e30b36e97fc7e7c65177c8edb49295060896a70f2dd`.|
|`76062647a`|Annotated both handlers. Exit 101. Studio test E0308: `welcome/review/tests.rs:143` supplied the rendered time string to `set_modified`. Cargo JSON SHA-256 `02050a4eb4e809f2c273bddefa0a8cfd3f79ea46208ca9dc30d141c0b4e3dd80`.|
|`a43595fb5`|Preserve the fixture's original `SystemTime` separately from the label, keeping the same-length, same-mtime substitution check. Successor under verification.|
|`3e6de2c45`|Isolated scan cancellation correction. Admit new session roots only after completion; fence delayed completion after cancellation. Requires its own tests before intake.|

The corrected pins are not aliases of CP4. If a successor is admitted, repeat source guards, application checks, all critical Forge cases and the applicable ownership and integrity journeys on its exact bytes. Keep the failed original in the record.

**Hold.** [CP4 source and inventory](wsp2-r12-cp4.md) · [20 divergent heads](wsp2-r12-divergence.md) · [custody](wsp2-retention.md). Only `70ed83ca63a7d985d11ce74ab5ed76e74a93a583`, tree `b6c80c89fdf97be847e56b506855115365cfeec2`, parent `441087ff79b7a9c8dad3784df4ef1e36a0c92557` is under review. No CP3c or R11 executable result transfers.

## Admission evidence required by #35

1. Confirm clean source before and after each stage. Root lock SHA-256 `3b07e723292a175ad666206c556fc82b34b1dca9690ed2787050a72a703a35cb`; Rune lock `b0c654d61f0bea29001dd3d168298299ab7e828f9b67662b6270e71c5abde916`. Preserve ordinary Studio and test executables separately with size, digest and transcript. Verify the actual ordinary release binary starts, renders, quits and launches again. Require the identity of the precise binary admitted to evaluation; separately built binaries need their own smoke checks.
2. **CP4 itself** must discover and execute the [four original regressions, both focus additions and Forge suite](wsp2-r12-producer.md#cp1-independent-disposition-and-corrected-source-replay). Confirm each name once, non-ignored and exactly one test run. Fresh profiles per failure. Preserve every result. Check all seven mapped bases with sensitive patches, automation/manual protection, reversed/custom mappings, explicit preset after mute, speculative preview vs Apply, saved and reopened audio. Render dry repeat, edited, undone, redone and cold-restored E4; compare finite non-silent decoded PCM and spectral change, not only container bytes. Verify accessible visible status and actual Sound focus at both sizes. [RE1 instructions](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7994231641).
3. Exercise actual Studio editing and delivery: channel append and keyboard routing, late MIDI callbacks, pattern copy after anchor and page changes, pending Forge draft and print ownership, floating isolation, recall of saved theme and navigation preference after restart, compact FX order/scroll, audio preview versus import, original and revised sessions, cold reopen, independent master and stems. Protect earlier projects. A test-only process cannot validate startup preferences.
4. Require evidence on #18, #19, #20, #21, #24, #25, #29 and #31. In particular interrupt recovery before publication, exercise corrupt and replaced siblings, move project families and substitute wrong same-name media. Verify original bytes, unchanged unrelated files, content of reopened audio, and no-clobber exports after moving collected copies. Stop if any plausible data-loss, silent substitution, unrepeatable save or stuck transport issue remains on admitted paths.
5. Keep installed-plugin execution excluded without exact local consent. Static review: root admission precedes scan completion. Test Add → cancel → rescan scope with an inert scanner only. Require no abandoned root execution, clear eligibility reasons and stale-target refusal. Reject unauthorized scan scope. Verify restart/capture and queue-rejection rollback before claiming plugin compatibility. No scope for native discovery by the musician.
6. Aligned key input is measured before bypass; bus meters and per-device tap peaks do not prove detector engagement. Test routing by changing key timing and measuring actual output with internal and external detection. Keep #33 blocked until tap, generation and rolling-state freshness are available. Record callback deadlines separately from the isolated collector timing probe. Preserve missing hardware evidence explicitly.

**Earliest decision:** Astra may admit a bounded musician session only after exact CP4 application evidence and the applicable gates above are reviewed and all material risks to the permitted workflow are resolved. Defer unsupported external or hardware paths explicitly. Issue the private neutral brief and local launch identity alone. Seal first-use chronology before directed questions. Do not supply engineering notes, target scores or workflow hints. Windows, musician and release approvals remain separate.

## Windows #36 — instructions only, no dispatch

Wait for a new explicit idle window and confirmation of source admission. Use the existing authorized Windows environment. Preserve previous launch cards, profiles, processes, settings, project originals, installed applications and device configuration. Stop at the end of the window or on return to personal use. No remote Windows alternative.

1. Confirm existing local, non-synced containment for worktree, private Cargo target, temp, application profile, recents, pairing, Browser, recovery and media copies. Confirm actual Windows Known Folder destinations separately: changing `USERPROFILE` alone is insufficient. Stop if isolation fails. No global changes or new accounts.
2. From the new checkout compare `git rev-parse HEAD 'HEAD^{tree}' 'HEAD^'`, `git status --porcelain` and both lock digests with the pin above. Use the existing Rust 1.100.1 MSVC toolchain and process-local target. Keep Cargo JSON private. Execute:

```powershell
cargo +1.100.1 build --locked --offline --release -j1 --manifest-path experimental/rune/Cargo.toml -p rizzdaw-rune --features workspace-experimental,manifold-experimental --bin studio --bin rune_delivery --message-format=json
```

3. Select ordinary `profile.test=false` executables from the private target. Confirm Windows accessibility and reference renderer, size and SHA-256. Verify two launches with a separate literal local command and expendable copy. Use only the approved output at its existing level with consent. No microphone, system-volume, DPI, driver, security or device changes. No installed plugin scanning by default.
4. Repeat CP4 evidence above natively, including physical keys, IME and UI Automation, focus between mixed-scale windows where available, relaunch after closing a floating window, relocation, occupied exports and independent playback. For separately authorized installed fixtures, test two instances, editor lifecycle, aux routing, latency and restoration. Stop on failure or loss of containment. Keep raw evidence local and report sanitized identities, observed behavior, failures and monitoring limits under #36.
