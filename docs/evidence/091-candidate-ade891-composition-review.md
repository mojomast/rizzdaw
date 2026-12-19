# 0.9.1 candidate ade89114 — Linux static composition review

Generated as release-engineering evidence on Linux. This verifies source
composition, correction scope and dependency graph inputs only; it is not a
build, test, Windows-gate, executable, package or ZIP result.

## Exact pin

- Branch: `task/091-integration`
- Commit: `ade891149c697030cdfde09803f814e01df3aea9`
- Tree: `0791f229611c7080d7b42bb38e301d26bf5cb711`

The local object exists as a commit and `git rev-parse <commit>^{tree}`
returns the exact tree above. The branch tip matched this commit when fetched.

## Required assembly inputs

`git merge-base --is-ancestor <input> ade89114...` succeeded for every row:

| Input | Commit | Result |
| --- | --- | --- |
| superseded corrected assembly input | `8e4e63ce42433211046d4a585ce3e4c88786308d` | ancestor |
| transient base | `15b7afc7dc0c7f97c670d5fbab9f21f6b18701fc` | ancestor |
| `task/091-rune-guard` | `5a2703862722b6c16d24f8de51a92a6202cf2cc6` | ancestor |
| `task/091-stream-identity` | `deac64e3a95f62839975484fa47ef36461a31001` | ancestor |
| `task/091-rune-entrypoints` original input | `a79b02450aca8f79e2fcbf50d5d871071d74d7d0` | ancestor |
| `task/091-rune-entrypoints` correction | `be524b9dfe0ead0d3d7bb80b32192eb278aaf077` | ancestor |
| `task/091-open-origin` | `4a528778e865d418f4e693bc1a4eebf9eafbc04b` | ancestor |

## Correction scope versus 8e4e63ce

The complete file list in `git diff --name-only 8e4e63ce..ade89114` is:

- `experimental/rune/Cargo.lock`
- `experimental/rune/Cargo.toml`
- `experimental/rune/src/bin/studio.rs`
- `experimental/rune/src/studio/journey.rs`

Static inspection confirms the declared correction scope:

- `positional_project_arg()` ignores dash-prefixed arguments, requires a
  case-insensitive `.rizz` or `.rizz.json` suffix, and honors a bare `--`
  separator. The QA reproduction `studio.exe --snap repro-snap.png --settle
  --scale 1 --size 1280x720 --scene precision` has no matching positional
  project argument under this source logic.
- `experimental/rune/Cargo.toml` now declares `rizzdaw-rune` version `0.9.1`.
- `experimental/rune/Cargo.lock` changes only the `rizzdaw-rune` package
  version from `0.0.1` to `0.9.1`.
- `adoptable_source` returns the final boolean expression directly after the
  Windows reparse check.
- the stale-file-chooser journey test compares the session source captured
  before dialog resolution rather than recomputing a canonical path.

No save, persistence, media, controller, packaging-script or root workspace
source file changed in this respin.

## Dependency graph inputs

| Lock | SHA-256 | Change versus 8e4e63ce |
| --- | --- | --- |
| `Cargo.lock` | `15ba11616d102cdb11be583c8b0a2525ddb5af444da248bc0b7da1df0dee1a71` | unchanged |
| `experimental/rune/Cargo.lock` | `784d539d1bdc7fd99cf59d4c2d9807e87c65c88c281b389436d9577451ecb838` | only `rizzdaw-rune` 0.0.1 → 0.9.1 |

Exact-pin inventories were regenerated rather than merely carried forward:

- root inventory: exit 0, 259 packages, no findings, no git sources;
- independent Rune inventory: 252 packages, exit 1 only for the intentional
  22 pinned-git explicit-review findings.

These inventories are dependency/license graph-input evidence only. They are
not executable, package, ZIP or native Windows-gate evidence.

## Version consistency

`docs/evidence/091-candidate-ade891-version-consistency.json` exits 0 for the
source checks: workspace, legacy desktop, CLI and independent `rizzdaw-rune`
all report 0.9.1. Packaged executable version evidence remains separate.

## Prior 8e4e63ce evidence

Windows Verification's focused exact-pin core/save evidence on 8e4e63ce is
potentially reusable because this respin does not touch save, persist, media
or controller logic. It remains revision-scoped pre-correction evidence and
does not replace the full authoritative gate on ade89114. The 8e4e63ce
`studio.exe --snap` defect is not release evidence for ade89114; the exact
fixed confirmation must be run on this pin.

## Not verified here

No native Windows gate, Studio executable, package build, extracted artifact,
compatibility matrix, visual acceptance, or owner BSL-1.0 policy decision is
claimed by this document.
