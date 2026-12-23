# Studio gates · #205

**Reason / old behaviour.** Root `--workspace` does not traverse Studio. Packaging builds `--bin studio` with default features. S1 uses two additional feature flags. A pinned workspace can fail independently of the root.

**New behaviour.** Python 3.11+, from repo root:

* `python3 -B experimental/rune/check_studio.py preflight` checks the pinned toolchain, Studio workspace identity, both git sources with exact revisions, and whole-workspace formatting.
* `python3 -B experimental/rune/check_studio.py dependencies` checks the locked desktop graph for every target in root policy including Windows UI Automation, using cargo-deny with `--metadata-path` support. Offline advisories reflect only the local database.
* `python3 -B experimental/rune/check_studio.py fast --base <upstream-SHA>` checks changed Rust files and both combined-feature test targets. It requires 14 exact non-ignored Gate 3 regressions. Repeat `--require studio module::tests::case` or `--require rizzdaw_rune controller::module::tests::case` for new tests. An ignored, missing, duplicate or unexecuted case fails. Use a private warm Cargo target. Pass the actual comparison base for multi-commit work.
* `python3 -B experimental/rune/check_studio.py integration` requires a clean isolated checkout, checks formatting, the default, Workspace, Manifold and combined target graphs, combined Clippy, packaged default release compilation, default tests and combined test binaries plus doctests. `journey-capture` is a compatibility cfg, not a shipped Studio profile. Cargo-deny gets a temporary copy of root policy scoped to the two locked git revisions. No exemption for arbitrary git sources. Do not count headless audio as output-device evidence.

**Affected crates and tasks.** Studio only. Proposed integration-owner hooks before summaries in `scripts/check-linux.sh` and `scripts/check.ps1`, respectively:

```bash
run studio python3 -B experimental/rune/check_studio.py integration
```

```powershell
@{ Name = 'studio'; Cmd = { python -B experimental/rune/check_studio.py integration } },
```

**Compatibility impact.** No project or public API changes. Keep root policy unchanged. Test-only headless playback bypasses physical output after rendering; manual real-device checks remain separate. Use disposable profiles, do not publish logs containing local paths. Any tracked or untracked worktree residue is a gate failure.

**Checks to rerun.** `python3 -B -m unittest test_check_studio` from `experimental/rune`, then both entry points. Run cold and warm timers with separate Linux and authorized Windows hosts; record target size and first failure, including missing tools. Measure before enabling automatic PR workloads or requiring checks. Keep full root and persistence fault-injection gates. Native Windows and branch protection are outstanding.
