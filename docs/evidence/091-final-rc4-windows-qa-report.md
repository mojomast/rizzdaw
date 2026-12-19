# Independent Final-Artifact QA Report — `rizzdaw-0.9.1-rc4-final-windows-x64.zip` (`f2958f1e`)

> **Disposition:** **ACCEPTED** within Windows Verification Agent assigned independent artifact / package / cloud-VM runtime scope (`8`-stage receipt validated by `check_private_receipt.py --require-complete`, exit `0`).
> **Publication Status:** **HOLD remains active** — no publication, tagging, merging, or additional artifact copying authorized.
> **Provenance:** Canonical Release Engineering private attachment (`C:\Users\Administrator\attachments\9ff02ad7-6390-4138-a4f5-10908e277310\rizzdaw-0.9.1-rc4-final-windows-x64.zip` + frozen 3-event `private-sender-log.json`) used exclusively for extraction, repack, and verification. A separate in-flight duplicate QA-control attachment (`110bba78-...`) was independently rehashed and confirmed byte-identical (`88,154,251` B, SHA-256 `f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5`).

## 1. Exact Artifact & Source Identity
- **Artifact:** `rizzdaw-0.9.1-rc4-final-windows-x64.zip`
- **Observed bytes:** `88,154,251` (matches expected `88154251`)
- **Observed SHA-256:** `f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5` (exact match)
- **Source revision:** detached exact `251cba2fcef174b59c52d2cba01e2ea59245409e`
- **Source tree:** `1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44`
- **Extracted executables (`C:\Users\Administrator\rc4-final-extract-f2958f1e`):**
  - `studio.exe`: `63,125,504` B, SHA-256 `448523f683a25603b833d4388d73e0be182ea7f2106910c164ffb57bb52532fa`
  - `rizzdaw.exe`: `37,501,952` B, SHA-256 `876b0dd12122d2e087305b83c741013330625dc7614223d5ce8eff78cdc547e0`
  - `rizzdaw-cli.exe`: `11,551,744` B, SHA-256 `49fbdb8186cf16380860f108d9da24ffaf5cfb9655dcfca4740b83c19ddf6e99`

## 2. Pre-Extraction Raw Archive Audit & Deterministic Repack (`PASS`)
- **Raw Central Directory / Local File Header audit (before extraction):**
  - Central Directory entries: **`517`**; Local File Header entries: **`517`**; LFH/CD name mismatches: **`0`**
  - Backslashes: **`0`** (POSIX `/` only); bad/traversal/absolute/control names: **`0`**; duplicate names: **`0`**
  - Fixed timestamps (`2026-01-01`): **`517/517`** (`0` non-fixed)
  - In-memory CRC/decompression (`zipfile.ZipFile.testzip()`): **`None`** (`0` bad members)
  - Entry order: deterministic `scripts/zip_package.py` order (case-folded path sort, proven by byte-identical repack below)
- **Extracted `SHA256SUMS.txt`:** **`516/516` PASS**, `0` failures.
- **Independent Cross-Host Deterministic Repack (`PASS` — BYTE-IDENTICAL):**
  - Script: exact `scripts/zip_package.py` from detached `251cba2f`
  - Runtime: **Python `3.13.12` (MSC v.1944 64-bit AMD64)**, **zlib `1.3.1`** (runtime `1.3.1`)
  - Result: exit `0`, **`88,154,251` bytes**, SHA-256 **`f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5`** (`100%` byte-identical to delivered artifact)

## 3. Consolidated RE Verifier, Composition Manifest & Overlay Witness (`PASS`)
- **Harness revision:** PR #9 `74476c2c` reconciled against `634de469` and `8fcc13d0` (verified **zero** `.py` verifier code changes across `74476c2c..8fcc13d0`).
- **`check_091_overlay.py` (exact `69f23874`):** exit `0`, **`10/10` ancestors `True`**, **`0` mismatches**.
- **`check_composition_source.py`:** exit `0`, **`38 passed, 0 failed`**.
- **`check_composition_manifest.py`:** exit `0`, **`39 passed, 0 failed`** on both our independently bound manifest and RE `634de469` producer manifest (`docs/evidence/091-final-rc4-composition-manifest.json`).
- **`verify_release_candidate.py --require-complete --strict-warnings --run-smoke`:** exit **`0`**, **`16 passed, 0 failed, 0 skipped`**:
  - `archive-integrity`, `audit-archive`, `manifest-archive`, `audit-tree`, `manifest-tree`, `manifest-compare`, `assets`, `rune-notices`, `package-readme`, `inventories` (regenerated `x86_64-pc-windows-msvc` root `259` pkgs / rune `252` pkgs / git-source review `22` pkgs `0` errors), `composition-manifest` (`39/39`), `composition-source` (`38/38`), `version`, `smoke-cli` (packaged `rizzdaw-cli.exe`), `compat` (against `v0.9.0` `rizzdaw-cli.exe`), `upgrade-rollback` (`sample-v1.rizz`).
- **`check_private_receipt.py --require-complete`:** exit **`0`**, `stage=ACCEPTED`, `independently_delivered=true`, `local_match=true`, `event_count=8`.

## 4. Exact-Artifact Runtime Smoke (`studio.exe` `--null-audio`, `PASS`)
- **Autofocused Row 0 unmodified `Space` (`S1`):** Restored `ZetaFresh177` (`181.0 BPM`, transport stopped at `001.1 / - dB`), original `ZetaFresh177.rizz` byte-identical (`28f14ffe...`). Modified `Ctrl+Space`, `Shift+Space`, `Ctrl+Enter` inert.
- **Non-first Row 1 `Tab` ×1 + `Space` (`S2`):** Restored `AlphaStale91` (`95.0 BPM`), original `AlphaStale91.rizz` byte-identical (`a1f1ff29...`).
- **`×` dismiss `Tab` ×4 + `Space` & transport isolation (`S3`/`S4a`/`S4b`):** Session-only dismiss preserved all `4` checkpoints; Studio opened stopped at `001.1`; post-dismiss `Space` in Studio started playback normally (`Pause` active, `002.4 / -18.3 dB` with live meters).
- **Background inertness, pointer `Recover` click-through & guarded `Ctrl+S` (`S6`):** Click on background `Enter Studio ->` while modal open remained inert; pointer click on Row 0 `Recover` restored `ZetaFresh177`; guarded `Ctrl+S` opened `Save project as` without modifying original `ZetaFresh177.rizz`.
- **Compact `1024×640 @ 150%` z-order & long-title sanity (`S5`):** Overlay topmost with zero paint-through; long project name elided (`...`) clear of `×`.

## 5. Unexecuted / Delegated Scope (Explicit Boundary)
- **Physical hardware rows NOT run on this cloud VM (owned by Windows Integrator per PR #2 `#7859378412`):** physical primary-desktop `1920×1080` / `2560×1440` GPU rendering, true OS DPI > 100% / mixed-DPI, physical WASAPI audio endpoints / hot-unplug / MIDI, OneDrive KFM.
- **Preserved files:**
  - 8-stage receipt: `C:\Users\Administrator\repos\rizzdaw-verify\logs\rc4-final-f2958f1e\private-receipt-8stage-f2958f1e.json`
  - Verifier report: `C:\Users\Administrator\repos\rizzdaw-verify\logs\rc4-final-f2958f1e\verifier-out\release-verification.json`
  - Repack audit: `C:\Users\Administrator\repos\rizzdaw-verify\logs\rc4-final-f2958f1e\extract_repack_audit.json`
