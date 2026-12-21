# RizzDAW 0.9.1 release notes

**DRAFT — not for publication. Generated from structured input, but release blockers remain open or final mode was not requested.**

Release version: `0.9.1`
Candidate revision: `251cba2fcef174b59c52d2cba01e2ea59245409e`

## Release candidate verification

- The final combined Windows x64 RC4 artifact `rizzdaw-0.9.1-rc4-final-windows-x64.zip` (88,154,251 bytes, SHA-256 `f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5`) is accepted within Windows QA's assigned artifact/package/cloud-VM scope. Native verification passed 16/16 consolidated checks with zero skipped, including version, packaged CLI smoke, v0.9.0 compatibility and upgrade/rollback; the independent deterministic repack is byte-identical.
  Evidence: RE receipt reconciliation 11/0 (`docs/evidence/091-final-rc4-re-receipt-reconciliation.json`); Windows QA final artifact report (`docs/evidence/091-final-rc4-windows-qa-report.md`).
- Exact source `251cba2fcef174b59c52d2cba01e2ea59245409e` / tree `1e81d53f5ae4398d7b81d581a60cf6c8e9cc7b44` passed composition-source validation 38/38, composition-manifest validation 39/39 and overlay witness validation 10/10 in final artifact QA.
  Evidence: Windows final verifier output (`docs/evidence/091-final-rc4-windows-release-verification.json`); RE composition manifest recheck (`docs/evidence/091-final-rc4-re-composition-manifest-check.json`).
- Exact detached source `251cba2fcef174b59c52d2cba01e2ea59245409e` completed the native Windows repository gate within cloud-VM scope: `fmt`, `perf`, `journeys`, `clippy`, `test-fault`, `deny` and `cleanroom` passed; `test` counted 1,452 passed, 5 owner-accepted WARP/software-renderer pixel-diff failures and 25 ignored. Locked persistence fault injection passed 88/88 and focused Rune Studio invalidation/close tests passed 5/5.
  Evidence: QA consolidated §7 closeout ingest (`docs/evidence/091-final-rc4-qa-section7-closeout-review.json`); QA control verdict ingest (`docs/evidence/091-final-rc4-qa-control-verdict.json`).
- Packaged Studio runtime smoke passed recovery keyboard row 0 and non-first row 1, dismiss and transport isolation, pointer Recover click-through, guarded Ctrl+S, background inertness, compact z-order and long-title sanity in the assigned cloud-VM scope.
  Evidence: Windows QA runtime smoke section (`docs/evidence/091-final-rc4-windows-qa-report.md`); QA consolidated §7 closeout ingest (`docs/evidence/091-final-rc4-qa-section7-closeout-review.json`); QA control verdict ingest (`docs/evidence/091-final-rc4-qa-control-verdict.json`).

## Display, startup and behavior notes

- Recommended minimum display resolution: **1920×1080** for standalone RizzDAW. Smaller or heavily scaled workspaces may require scrolling or collapsed panels.
  Evidence: [Owner C1 convergence wording](https://github.com/mojomast/rizzdaw/blob/a2d06e44cd6e6743453a12c1b4f8d24fe3405066/docs/handoff/091-convergence.md); Windows QA final artifact report (`docs/evidence/091-final-rc4-windows-qa-report.md`).
- The retained package template describes the packaged Night Market demo. First run opens the Welcome screen; Night Market is a bundled demo choice rather than the first-run startup surface itself.
  Evidence: [Owner C1 convergence wording](https://github.com/mojomast/rizzdaw/blob/a2d06e44cd6e6743453a12c1b4f8d24fe3405066/docs/handoff/091-convergence.md); Package README validation (`docs/evidence/091-final-rc4-static-preflight/package-readme.json`); Windows QA final artifact report (`docs/evidence/091-final-rc4-windows-qa-report.md`).
- F12 opens the diagnostics overlay; second-F12 toggle behavior is inherited unchanged.
  Evidence: [Owner C1 convergence wording](https://github.com/mojomast/rizzdaw/blob/a2d06e44cd6e6743453a12c1b4f8d24fe3405066/docs/handoff/091-convergence.md).

## Dependency and license review

- Bundled asset notices for Inter 4.1, JetBrains Mono 2.304 and Lucide 0.468.0 are present with their required license texts in the exact final artifact.
  Evidence: Final license notice review (`docs/evidence/091-final-rc4-license-notice-review.json`).
- MPL source availability: the 14 MPL-2.0 runtime dependencies are unmodified crates.io registry packages with locked checksums. Their source code is available from the corresponding crates.io package pages: `audio_thread_priority 0.35.1` (https://crates.io/crates/audio_thread_priority/0.35.1), `option-ext 0.2.0` (https://crates.io/crates/option-ext/0.2.0), and each Symphonia 0.6.1 component crate: `symphonia` (https://crates.io/crates/symphonia/0.6.1), `symphonia-bundle-flac` (https://crates.io/crates/symphonia-bundle-flac/0.6.1), `symphonia-bundle-mp3` (https://crates.io/crates/symphonia-bundle-mp3/0.6.1), `symphonia-codec-adpcm` (https://crates.io/crates/symphonia-codec-adpcm/0.6.1), `symphonia-codec-pcm` (https://crates.io/crates/symphonia-codec-pcm/0.6.1), `symphonia-codec-vorbis` (https://crates.io/crates/symphonia-codec-vorbis/0.6.1), `symphonia-common` (https://crates.io/crates/symphonia-common/0.6.1), `symphonia-core` (https://crates.io/crates/symphonia-core/0.6.1), `symphonia-format-mkv` (https://crates.io/crates/symphonia-format-mkv/0.6.1), `symphonia-format-ogg` (https://crates.io/crates/symphonia-format-ogg/0.6.1), `symphonia-format-riff` (https://crates.io/crates/symphonia-format-riff/0.6.1), and `symphonia-metadata` (https://crates.io/crates/symphonia-metadata/0.6.1). This source-availability statement must accompany the final distribution page or release notes.
  Evidence: MPL registry/source review (`docs/evidence/091-final-rc4-license-notice-review.json`); Exact final dependency inventory (`docs/evidence/091-final-rc4-dependency-inventory.json`).

## Known limitations

- Publication remains on HOLD. Package/cloud, native-source and cloud interactive acceptance do not authorize publication, tagging, merging or live distribution. Physical hardware/desktop rows, remaining explicit gate dispositions and owner publication authorization remain open.
  Evidence: Readiness manifest (`docs/handoff/091-readiness.json`); Acceptance scope boundary (`docs/evidence/091-final-rc4-re-receipt-reconciliation.json`); Final C1 residual list (`docs/handoff/091-final-residual-list.md`); Residual interactive closure evidence (`docs/evidence/091-final-rc4-residual-pair-menu-quit-review.json`).
- Cloud QA did not claim physical primary-desktop/GPU/DPI/WASAPI/MIDI/OneDrive rows. Those rows remain Windows Integrator/owner acceptance work on the exact final artifact.
  Evidence: Delegated QA scope (`docs/evidence/091-final-rc4-windows-qa-report.md`); RE physical evidence pre-review (`docs/evidence/091-final-rc4-physical-pre-review.json`).
- Windows 10/11 x64 is the intended packaged target. Linux is tested from source but is not a packaged verified 0.9.1 target; macOS is unsupported.
  Evidence: Supported-platform readiness declaration (`docs/handoff/091-readiness.json`).
- Upgrade/rollback verification is CLI-only project-format evidence using the released 0.9.0 CLI, exact final packaged CLI and `sample-v1.rizz`. It does not cover installer or shell integration, GUI recovery, hardware, user-data migration, or rollback of application state; physical rollback limitations remain part of the pending hardware acceptance rows.
  Evidence: Windows final verifier output (`docs/evidence/091-final-rc4-windows-release-verification.json`); RE final acceptance scope (`docs/evidence/091-final-rc4-re-receipt-reconciliation.json`); [Owner C1 convergence wording](https://github.com/mojomast/rizzdaw/blob/a2d06e44cd6e6743453a12c1b4f8d24fe3405066/docs/handoff/091-convergence.md).
- The portable ZIP container is byte-reproducible through the pinned packaging script, but executable byte reproducibility is not established: all three packaged executables embed wall-clock PE/COFF timestamps exactly matching producer link times. The frozen artifact bytes remain the C1 candidate; package-only hardening tooling is deferred isolated engineering and requires a new durable owner decision before any successor, MSI or replacement artifact.
  Evidence: PE timestamp reproducibility review (`docs/evidence/091-final-rc4-binary-reproducibility-review.json`); Exact producer/QA toolchain evidence (`docs/evidence/091-final-rc4-toolchain-evidence.json`); Deferred package-hardening contingency (`docs/changes/CR-draft-091-package-hardening.md`).

## Release gate status

This is a draft because 2 tracked release blocker(s) remain open or `--final` was not requested.
