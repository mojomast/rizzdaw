# 0.9.1 final RC4 verifier invocation

Publication remains on HOLD. This file is the Release Engineering invocation contract for the exact final combined RC4 artifact. Combined source `7d8cb2f991aa178436334d2e64a0b902f4e5b7e7`, corrective successor `0419f27bed343144aa083aaf69d6e5cfc160cbae` and test-only descendant `0b602facfc7cc86e0bc7fb0724dc89d666761d3b` remain rejected; initial rehearsal `d016680dbc27507b2fc535183ab2cf9ff8db0713` is superseded; branch descendants `9f932476`/`fadfa7ee` are excluded supplementary work only. Exact detached `251cba2fcef174b59c52d2cba01e2ea59245409e` / tree `1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44` is the selected final combined source. Exactly one private artifact now exists: `rizzdaw-0.9.1-rc4-final-windows-x64.zip`, 88,154,251 bytes / SHA-256 `f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5`. RE independently rechecked the completed composition manifest 39/0, archive integrity 10/0, payload SHA256SUMS 516/516, inventory 517/517 and same-host byte-identical repack, then froze the sender log at `TRANSFER_INITIATED` and delivered the artifact privately to Windows Verification Agent session `8586c001a9014d108028e349ae196b57` (`docs/evidence/091-final-rc4-transfer-initiation.json`). Receiver rehash, raw audit before extraction, runtime/final verification and final ACCEPTED/REJECTED receipt remain pending. This is not final artifact acceptance or publication authorization.

## Required inputs

- exact final commit: `251cba2fcef174b59c52d2cba01e2ea59245409e` (full 40 lowercase hex)
- exact final tree: `1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44` (full 40 lowercase hex)
- exact final ZIP: `rizzdaw-0.9.1-rc4-final-windows-x64.zip`, externally measured as 88,154,251 bytes / SHA-256 `f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5`
- exact extracted trusted package root: `<EXTRACTED_ROOT>`
- matching source checkout at `251cba2fcef174b59c52d2cba01e2ea59245409e`: `<SOURCE_ROOT>`
- Windows integrator composition manifest: `docs/evidence/091-final-rc4-composition-manifest.json`
- frozen three-event sender log: `docs/evidence/091-final-rc4-private-sender-log.json`; receiver log: `<PRIVATE_RECEIPT_JSON>` once QA returns it; exact declared verification scope: `C1 final combined RC4 artifact verification: raw archive audit before extraction, consolidated package verification, runtime C1 rows, owner-carried R4 gaps, native Windows interactive verification, and physical primary-desktop/GPU/DPI/audio-endpoint evidence as assigned; no publication authorization`; approved private route: `Private Devin attachment`
- accepted usability input: `f92979da49343cd9c739439d4b2fa7e89d178b4a` unless owner explicitly accepts a later successor
- successor-aware overlay checker: exact revision `69f2387435b2b0c764256d812196d655132ec087` / tree `32480559592ff84c92ef9e467b5648cffcf70f4d`
- independently Linux-reviewed Welcome successor pins: `251cba2fcef174b59c52d2cba01e2ea59245409e` / `1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44` / Welcome blob `a0ab6b3b1ecb77cdc818f4c6d2e0a299f0ef58ef`; never derive these from the proposed final candidate
- currently accepted template-location input/tree: `8cd1af7040e671a802582be50a733aaf2be85d4e` / `8cd9f861c55ae9e2667fac20f4e3eba49dfaa607` unless owner accepts a later successor; retained base `dbef78e2648715077db70e86d5e25525b2e9f67b` remains part of input accounting
- exact regenerated revision-scoped inventories: `docs/evidence/091-final-rc4-dependency-inventory.json`, `docs/evidence/091-final-rc4-rune-dependency-inventory.json`, `docs/evidence/091-final-rc4-rune-git-source-review.json` (the Rune inventory intentionally reports 22 git-source findings; the companion git-source review passes 22/22 with zero errors, while owner/integrator approval remains separate)
- released 0.9.0 CLI: `<OLD_CLI>` and upgrade fixture `<UPGRADE_PROJECT>`
- packaging variant, expected `release` unless integrator/owner declares otherwise

## 1. Template-location successor evidence

Run before final composition acceptance if the template input is a successor over `dbef78e2`:

```bash
python3 -B docs/handoff/check_template_location_successor.py \
  <TEMPLATE_SUCCESSOR_EVIDENCE_JSON> \
  --repo-root <SOURCE_ROOT> \
  --portable-compile \
  --json <OUT>/template-location-successor.json
```

Required physical rows are real Ctrl+N from Welcome with absent/existing/obstructed project home, install-pointed MRU, cancel/no writes to install, sibling project/take location, ordinary Save As, retained in-place-save regression, non-overlapping bounded Welcome refusal layout at 1280x800 and 1024x640 logical, and clean Studio footer refusal layout.

## 2. Welcome recovery/bottom-strip successor evidence

Run against the structured producer/QA evidence for the redesigned corrective successor over rejected `7d8cb2f9`/`0419f27b`/`0b602fac` (`docs/handoff/091-welcome-recovery-evidence.template.json` is the schema v3 collection template):

```bash
python3 -B docs/handoff/check_welcome_recovery_successor.py \
  <WELCOME_RECOVERY_SUCCESSOR_EVIDENCE_JSON> \
  --expected-candidate-revision 251cba2fcef174b59c52d2cba01e2ea59245409e \
  --expected-candidate-tree 1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44 \
  --json <OUT>/welcome-recovery-successor.json
```

The producer schema-v3 machine evidence is now closed at 8/8 under the externally pinned invocation; use `docs/evidence/091-rehearsal-251cba-producer-v3-evidence.json` and RE replay `docs/evidence/091-rehearsal-251cba-producer-v3-check.json` as the reference shape. Interpret geometry command metadata through the owner/Linux erratum: the actual log is the six-test `cargo test --bin studio recovery_modal` suite, while the narrower embedded `recovery_modal_fits_every_viewport_at_any_zoom` filter selects one test. `proof251c/rows.json` is interaction/capture metadata; dimensional evidence is the per-row evidence object. Final artifact verification must still rerun/verify required runtime rows on the extracted final package, including physical primary-desktop/GPU/DPI/audio-endpoint coverage.

Required coverage is the owner-amended C1 development-rehearsal matrix from `task/091-team-handoff` `9db46c4e8ff8f114d5ae59c777f6bf029ffa3360`, as scoped by exact-target arbitration in `52a31040bae3c909a899f473ddcfee905b2fef3a` / PR #2 comment `7857631093`; it supersedes the former exact 20-row matrix from PR #2 comments `7853267005`/`7854530426`. Evidence must externally bind exact `251cba2f` / `1e81d53f` through the checker arguments and contain exactly one row for each scenario P1/P2/C/K/E, unique runtime row IDs, physical pixels, OS DPI, pre-zoom logical client size, app zoom and actual layout size separately. P1 is 1920x1080 or larger before app zoom, 100%, 4+ offers and notice, with full interaction and the required actual Recover/restoration proof. P2 is primary-desktop-sized, 100%, one long-title offer and no notice, with readable controls, a clear dismiss target and focus return. C targets 1600x900, 100%, one offer and notice, with essential actions and notice. K targets 1280x720 or 1366x768, 100%, 4+ offers and no notice, with readable actions and navigation to the last offer. E targets 1024x640 before app zoom at 150%, 4+ offers and notice, producing approximately 683x427 layout; controls may start offscreen, but Recover and dismiss must be reachable by recorded reasonable navigation or scrolling and become fully visible/clickable. For C/K/E representative target rows, a narrow client-size reduction caused by documented window chrome (at most 32 logical pixels per axis) is acceptable when the row records the conversion; this does not relax real P1/P2 primary-desktop coverage. Keyboard, pointer, focus, scrolling/session-only dismissal and no-background-activation evidence are required somewhere across the matrix, not in every smoke row; a trap, crash, data loss or inaccessible essential action blocks, while Tier-4/cosmetic-only observations do not block by themselves. Geometry regression coverage must include a passing bottom-strip/modal viewport regression test (`recovery_card_never_crosses_bottom_strip`, implementor-named `recovery_card_never_crosses_the_strip_at_any_zoom`, or actual `251cba2f` test `recovery_modal_fits_every_viewport_at_any_zoom`) across 0/1/2/4/8 offers, both notice states, scaled dimensions, compact height 640 and existing zooms. The evidence must include `space_activation_proof` showing live focused Space activates Recover and dismiss, no Space/transport leakage occurs inside the modal, and normal transport still works outside recovery. The P1 row must click `Recover` and prove newest-autosave restoration, correct project selection, original unchanged, guarded Save preserved and explicit Save As preserved.

## 3. Source composition and overlay witness

```bash
python3 -B docs/handoff/check_composition_manifest.py \
  docs/evidence/091-final-rc4-composition-manifest.json \
  --repo-root <SOURCE_ROOT> \
  --expect-candidate-revision 251cba2fcef174b59c52d2cba01e2ea59245409e \
  --expect-candidate-tree 1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44 \
  --expect-artifact-sha256 f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5 \
  --expect-artifact-bytes 88154251 \
  --expected-usability-input f92979da49343cd9c739439d4b2fa7e89d178b4a \
  --expected-template-location-input 8cd1af7040e671a802582be50a733aaf2be85d4e \
  --expected-template-location-tree 8cd9f861c55ae9e2667fac20f4e3eba49dfaa607 \
  --expected-device-memory-input 36107ba33b7e951001ed7ed9beaadc98f4b5d6d3 \
  --expected-device-memory-tree b2fc5196e8254eb93bf22278658a84febe1ee598 \
  --expected-menu-hint-input 4c64746d148d4c53938509aa19226f5394ba756c \
  --expected-menu-hint-tree e442fe27362400b12a24d6fe49dea1a48f9453a9 \
  --expected-overlay-checker-revision 69f2387435b2b0c764256d812196d655132ec087 \
  --expected-welcome-successor-revision 251cba2fcef174b59c52d2cba01e2ea59245409e \
  --expected-welcome-successor-tree 1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44 \
  --expected-welcome-successor-blob a0ab6b3b1ecb77cdc818f4c6d2e0a299f0ef58ef \
  --json <OUT>/composition-manifest.json

python3 -B docs/handoff/check_composition_source.py \
  --repo-root <SOURCE_ROOT> \
  --candidate-revision 251cba2fcef174b59c52d2cba01e2ea59245409e \
  --expected-usability-input f92979da49343cd9c739439d4b2fa7e89d178b4a \
  --expected-template-location-input 8cd1af7040e671a802582be50a733aaf2be85d4e \
  --expected-device-memory-input 36107ba33b7e951001ed7ed9beaadc98f4b5d6d3 \
  --expected-menu-hint-input 4c64746d148d4c53938509aa19226f5394ba756c \
  --json <OUT>/composition-source.json

python3 -B <CHECK_091_OVERLAY_PY> \
  251cba2fcef174b59c52d2cba01e2ea59245409e 1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44 --r4-inputs \
  --location-successor 8cd1af7040e671a802582be50a733aaf2be85d4e 8cd9f861c55ae9e2667fac20f4e3eba49dfaa607 \
  --device-memory 36107ba33b7e951001ed7ed9beaadc98f4b5d6d3 b2fc5196e8254eb93bf22278658a84febe1ee598 \
  --menu-hints 4c64746d148d4c53938509aa19226f5394ba756c e442fe27362400b12a24d6fe49dea1a48f9453a9 \
  --welcome-successor 251cba2fcef174b59c52d2cba01e2ea59245409e 1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44 a0ab6b3b1ecb77cdc818f4c6d2e0a299f0ef58ef \
  > <OUT>/overlay-witness.json
```

`<CHECK_091_OVERLAY_PY>` is the successor-aware checker at exact revision `69f2387435b2b0c764256d812196d655132ec087` / tree `32480559592ff84c92ef9e467b5648cffcf70f4d` from `task/091-team-handoff`. It supersedes stale `23ca8cd4`/`c7baa239`/`459c0d22`/`6e0dcf74` witnesses and diagnostic-only `a2ff112f`. Pin the same full checker revision and the same three independent Welcome commit/tree/blob values in both the composition-manifest verification and consolidated final verification. The overlay invocation must retain `--r4-inputs`, `--location-successor`, `--device-memory` and `--menu-hints` exactly as written and must append the independent Linux-reviewed `--welcome-successor` commit/tree/blob pins. Historical `0b602fac` is ancestry only. Exact checker `69f2387435b2b0c764256d812196d655132ec087` binds the sole approved `experimental/rune/src/bin/studio.rs` exception blob `cea568419f8a4470cc833ae913b558ad2909cefb`; when run byte-identically against current rehearsal `251cba2f` it reports all ancestors true and zero mismatches. Any other path or blob change requires explicit delta review and corresponding witness update before use. `check_composition_source.py` is a scoped source-effects gate: it rejects the exact `7d8cb2f9` unbounded shape and the `0419f27b`/`0b602fac` cap-only shape even if helper names change, does not reject a structurally different modal/reflowed/compact design merely because legacy `fn recovery_layout` or `pub fn view` helper names are absent, and now positively requires the active recovery modal exemption from the plain-Space transport capture (passing `251cba2f` 38/38 while rejecting `d016680d` 37/1 on exactly that missing guard). Physical viewport operability evidence remains authoritative.

## 4. Raw archive and deterministic repack

Before extraction, validate raw archive member names and payload identity through the consolidated verifier below. For the producer/repack comparison:

```bash
python3 -B scripts/zip_package.py <EXTRACTED_ROOT> <OUT>/repack.zip
sha256sum rizzdaw-0.9.1-rc4-final-windows-x64.zip <OUT>/repack.zip
cmp rizzdaw-0.9.1-rc4-final-windows-x64.zip <OUT>/repack.zip
```

Acceptance requires byte-for-byte equality. `scripts/zip_package.py` must be the exact source-controlled producer revision recorded in the composition manifest; do not use manual `Compress-Archive`. RE's exact R4 probe found Python's host-dependent ZIP `create_system` metadata is the sole Linux/Windows repack difference; see `docs/evidence/091-r4-repack-portability-probe.json` and integrator-owned hardening request `docs/changes/CR-draft-zip-portable-repack.md`. Do not waive final `cmp`; either run producer/repack on matching supported hosts or apply the reviewed portability hardening before cross-host comparison.

## 5. Exact artifact transfer evidence

Use the fully pinned recipient-bound checker; substitute the final artifact identity and actual receiver/witness values:

```bash
python3 -B docs/handoff/check_artifact_transfer.py <TRANSFER_EVIDENCE_JSON> \
  --expected-sha256 f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5 \
  --expected-bytes 88154251 \
  --expected-receiver 8586c001a9014d108028e349ae196b57 \
  --expected-source-revision 251cba2fcef174b59c52d2cba01e2ea59245409e \
  --expected-source-tree 1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44 \
  --expected-sender-role windows-integrator \
  --expected-transfer-owner-role release-engineering \
  --expected-receiver-role windows-verification \
  --expected-receipt-witness 'Windows Verification Agent session 8586c001a9014d108028e349ae196b57' \
  --json <OUT>/artifact-transfer-check.json
```

Also require the complete ordered receiver log against the actual local final ZIP bytes. This binds receiver, actual content, expected source revision/tree/byte count/SHA-256, frozen three-event sender log, declared matrix scope, approved private route and all eight receipt stages through ACCEPTED:

```bash
python3 -B docs/handoff/check_private_receipt.py <PRIVATE_RECEIPT_JSON> \
  --local rizzdaw-0.9.1-rc4-final-windows-x64.zip \
  --sender-log docs/evidence/091-final-rc4-private-sender-log.json \
  --expected-scope 'C1 final combined RC4 artifact verification: raw archive audit before extraction, consolidated package verification, runtime C1 rows, owner-carried R4 gaps, native Windows interactive verification, and physical primary-desktop/GPU/DPI/audio-endpoint evidence as assigned; no publication authorization' \
  --expected-mechanism 'Private Devin attachment' \
  --expected-receiver 'Windows Verification Agent session 8586c001a9014d108028e349ae196b57' \
  --expected-revision 251cba2fcef174b59c52d2cba01e2ea59245409e \
  --expected-tree 1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44 \
  --expected-sha256 f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5 \
  --expected-bytes 88154251 \
  --require-complete
```

## 6. Consolidated final artifact verification

Use Python 3.12+ because smoke/compatibility execute packaged CLIs:

```bash
python3 -B docs/handoff/verify_release_candidate.py \
  <EXTRACTED_ROOT> \
  --zip rizzdaw-0.9.1-rc4-final-windows-x64.zip \
  --output-dir <EMPTY_VERIFIER_OUT> \
  --release-version 0.9.1 \
  --source-revision 251cba2fcef174b59c52d2cba01e2ea59245409e \
  --source-root <SOURCE_ROOT> \
  --run-smoke \
  --old-cli <OLD_CLI> \
  --upgrade-project <UPGRADE_PROJECT> \
  --strict-warnings \
  --expected-zip-sha256 f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5 \
  --readme-variant release \
  --root-inventory docs/evidence/091-final-rc4-dependency-inventory.json \
  --rune-inventory docs/evidence/091-final-rc4-rune-dependency-inventory.json \
  --git-source-review docs/evidence/091-final-rc4-rune-git-source-review.json \
  --composition-manifest docs/evidence/091-final-rc4-composition-manifest.json \
  --expected-usability-input f92979da49343cd9c739439d4b2fa7e89d178b4a \
  --expected-template-location-input 8cd1af7040e671a802582be50a733aaf2be85d4e \
  --expected-template-location-tree 8cd9f861c55ae9e2667fac20f4e3eba49dfaa607 \
  --expected-device-memory-input 36107ba33b7e951001ed7ed9beaadc98f4b5d6d3 \
  --expected-device-memory-tree b2fc5196e8254eb93bf22278658a84febe1ee598 \
  --expected-menu-hint-input 4c64746d148d4c53938509aa19226f5394ba756c \
  --expected-menu-hint-tree e442fe27362400b12a24d6fe49dea1a48f9453a9 \
  --expected-overlay-checker-revision 69f2387435b2b0c764256d812196d655132ec087 \
  --expected-welcome-successor-revision 251cba2fcef174b59c52d2cba01e2ea59245409e \
  --expected-welcome-successor-tree 1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44 \
  --expected-welcome-successor-blob a0ab6b3b1ecb77cdc818f4c6d2e0a299f0ef58ef \
  --require-complete
```

Acceptance requires `verify_release_candidate: passed` with zero failed and zero incomplete skipped steps. This covers archive integrity/layout, manifests/checksums, notices, version/assets/README provenance, dependency inventories, composition manifest/source validation, smoke, compatibility and upgrade/rollback. It does not close native Windows interactive, physical hardware, real-GPU, signing or owner authorization gates.

**Scope note:** exact `251cba2f` / `f2958f1e...` remains the frozen private C1 candidate. The PE timestamp finding is real, but the earlier comment reference `7859800957` is not a durable GitHub decision record and must not be used to trigger a respin, MSI delivery or rehearsal. Current owner direction is to preserve the original bytes and keep the successor tooling as isolated engineering only.

## 7. Proposed post-C1 distribution package-hardening tooling (not a C1 respin gate)

`docs/handoff/091-package-hardening-evidence.template.json`, `check_package_hardening_evidence.py` and `inspect_pe_reproducibility.py` are preserved as optional isolated engineering for a future, explicitly owner-directed distribution-packaging successor. They are **not** part of the frozen private C1 acceptance matrix and must not be invoked as a reason to respin or replace `f2958f1e...` without a new durable owner decision.

If the owner later authorizes such a successor, its evidence must record exact runtime source commit/tree, package-only provenance, normalized COFF timestamps for `studio.exe`, `rizzdaw.exe` and `rizzdaw-cli.exe`, at least two clean deterministic rebuild outputs that match the packaged executables byte-for-byte, exact MSI byte/hash identity and metadata evidence, copied root changelog hash/content clauses, and producer preflight validation. No production runtime-source delta or new rehearsal matrix should be inferred from the tooling alone.

The consolidated verifier exposes this as the optional step `package-hardening` only when `--require-package-hardening` and the evidence/MSI inputs are explicitly supplied. It is deliberately not required by current `--require-complete` C1 acceptance. A future invocation, only after explicit owner authorization, would add:

```bash
  --require-package-hardening \
  --package-hardening-evidence <PACKAGE_HARDENING_EVIDENCE_JSON> \
  --msi <HARDENED_MSI> \
  --expected-msi-sha256 <HARDENED_MSI_SHA256>
```

The standalone header diagnostic remains available as:

```bash
python3 -B docs/handoff/inspect_pe_reproducibility.py <EXTRACTED_ROOT>/studio.exe <EXTRACTED_ROOT>/rizzdaw.exe <EXTRACTED_ROOT>/rizzdaw-cli.exe --require-normalized --json <OUT>/pe-normalization.json
```

## 8. Remaining native/interactive combined-gate rows

Windows QA/integrator must separately execute on the exact final artifact/source:

- exact 7190-second mtime accounting;
- keyboard navigation/activation and scaled capture evidence beyond scale 1.0;
- worker/session invalidation evidence;
- rapid close/menu Quit coverage;
- affected focused regressions;
- final source gate/fault injection;
- real-GPU, mixed-DPI, physical audio/MIDI and rollback-limitation evidence.

No publication or tag is authorized by this template.
