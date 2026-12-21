# 0.9.1 integration input 8e4e63ce — Linux static composition review

Generated as release-engineering evidence on Linux. This verifies source
composition and unchanged dependency graph inputs only; it is not a build,
test, Windows-gate, executable, package or ZIP result.

## Exact input pin

- Branch: `task/091-integration`
- Commit: `8e4e63ce42433211046d4a585ce3e4c88786308d`
- Tree: `5375c314b18f02d536ad0030a14d94ba27fc9d41`

The local object exists as a commit and `git rev-parse <commit>^{tree}`
returns the exact tree above.

## Required assembly inputs

`git merge-base --is-ancestor <input> 8e4e63ce...` succeeded for every row:

| Input | Commit | Result |
| --- | --- | --- |
| transient base | `15b7afc7dc0c7f97c670d5fbab9f21f6b18701fc` | ancestor |
| `task/091-rune-guard` | `5a2703862722b6c16d24f8de51a92a6202cf2cc6` | ancestor |
| `task/091-stream-identity` | `deac64e3a95f62839975484fa47ef36461a31001` | ancestor |
| `task/091-rune-entrypoints` | `a79b02450aca8f79e2fcbf50d5d871071d74d7d0` | ancestor |
| `task/091-open-origin` | `4a528778e865d418f4e693bc1a4eebf9eafbc04b` | ancestor |

## Dependency graph inputs

No diff was reported for `Cargo.lock`, `experimental/rune/Cargo.lock` or
`deny.toml` between `15b7afc7` and `8e4e63ce`. Lock content hashes are unchanged
from the diagnostic f539/15b7 graph inputs:

| Lock | SHA-256 |
| --- | --- |
| `Cargo.lock` | `15ba11616d102cdb11be583c8b0a2525ddb5af444da248bc0b7da1df0dee1a71` |
| `experimental/rune/Cargo.lock` | `dc7b42daa8bc79dde355c3636772efe1e65f4502ad817bcd4bbae30c339d4b23` |

The f539 root/Rune inventories therefore remain valid graph-input evidence for
this input, subject to final respin exact-pin Windows target graph and generated
packaged notices. They are not executable or package evidence.

## Static packaging/source observations

- `scripts/package.ps1` differs from 15b7afc7. Static inspection at this pin
  shows an explicit `--target <triple>` Rune build and triple-specific Studio
  copy path, Python factory generator exclusion, and generation of a packaged
  `SHA256SUMS.txt`. These static facts still require extracted-package audit
  and smoke evidence on the exact artifact.
- `experimental/rune/Cargo.toml` still declares `rizzdaw-rune` version `0.0.1`.
  The exact-pin checker output is retained in
  `docs/evidence/091-integration-8e4e-version-consistency.json` and exits 1 as
  expected until the source-assembly version blocker is resolved or explicitly
  accepted.

## Respin reconciliation

After this static composition review, Windows Verification reported focused
exact-pin evidence in PR #2 comment `7821615136`: the reusable core/save checks
passed, but `studio.exe --snap ...` incorrectly treats `--snap` as a positional
project path and exits 1. Linux composition guidance in PR #2 comment
`7821497644` says to fold Studio/clippy corrections into the next planned
correction with no duplicate candidate gate. Therefore 8e4e63ce is a corrected
joint-assembly input and diagnostic evidence base, not a release-candidate pin
expected to receive the full independent gate.

## Not verified here

No full native Windows gate, Studio executable, package build, extracted artifact,
compatibility matrix, visual acceptance, or owner BSL-1.0 policy decision is
claimed by this document.
