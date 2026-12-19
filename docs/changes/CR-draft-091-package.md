# 0.9.1 desktop package — offline guides and examples

**Status:** Draft, 2026-12-17. Integrator approval pending.

Candidate implementation note: static inspection of `ade89114` shows the
explicit Studio target output, factory-generator exclusion, packaged
`SHA256SUMS.txt` and 0.9.1 Rune package-version requirements are assembled.
Windows Verification's independent pristine-`ade89114` rebuild passed package
layout, 514/514 checksum, contamination and clean-location boot/CLI evidence
(see `docs/evidence/091-candidate-ade891-windows-gate.json`), but that rebuild
is not the reported integrator rc3 ZIP. It also confirmed the current package
omits independent Rune notices. Full asset/smoke/compatibility matrices,
exact reported-artifact verification and independent Rune notices remain
open; the owner has approved BSL-1.0 for the two Rune clipboard-chain crates.

## Reason

The 0.9.1 desktop release needs the help and example files used by the
features in `405340f3`. Preserve the existing license gate (R-LIC-02).
This request concerns integrator-owned packaging, not the frozen core API.

## Old behaviour

The `v0.9.0` and `405340f3` versions of `scripts/package.ps1` are identical.
The latter ships guides with nine new unresolved local links: `agent-guide.md`
links to agent modulation, sound design, Listen design, its report schema and
Glass Orchard; `inspire-mixer.md` links to routing; `sound-bass.md` links to
Forge, modulation and Listen. The screenshot pass cannot catch these.
Built-in style IDs work without disk packs, but the documented directory-based
`style --check` and `style --generate` commands need actual files.

Release Engineering's baseline audit of the released 0.9.0 ZIP also found the
factory source generators `examples/factory/generate.py`, `score.py` and
`sound.py` in the user package. They are development inputs, require
`numpy`/`scipy`, and must not carry forward. See
`docs/evidence/091-release-tree-audit.md`.

## New behaviour

In the full package branch of `scripts/package.ps1`, retain existing contents
and add the following tracked inputs at their repository-relative paths:

- **Before screenshot discovery**, add these `docs/` guides to the existing
  copy list: `agent-modulation.md`, `agent-sound-design.md`, `first-run.md`,
  `flow-automation.md`, `forge.md`, `forge-design.md`, `forge-playback.md`,
  `forge-warp-quality.md`, `listen.md`, `listen-design.md`, `modulation.md`,
  `modulation-design.md`, `routing.md`, `styles.md`.
- Under `docs/schema/`, ship `forge-patch.schema.json`, `listen.schema.json`,
  `modulators.schema.json`, `style.schema.json`, `rizz-preset-v1.schema.json`
  and `rizz-project-v1.schema.json` from the release pin.
- Add `examples/forge/prism-relay.recipe.json`, `examples/styles/minimal/style.json`,
  `examples/styles/dubstep/style.json` and `examples/styles/dubstep/README.md`.
  The last is the pack guide linked from `styles.md`. No additional genres.

Create parent directories and fail on missing inputs. Keep the CLI beside
the desktop executable for first-run and browser creation. For the Rune
candidate, build `studio` from the independent `experimental/rune` workspace
with `--locked` (and `--offline` when requested), a dedicated target dir, and
an explicit target-triple output contract: either pass `--target <triple>` and
copy that exact triple-specific output or reject `CARGO_BUILD_TARGET`/config
target overrides. Never copy from a caller-redirected or stale default target.
Install `studio.exe` beside the legacy desktop executable and CLI. Before
packaging, make the independent `experimental/rune` package version consistent
with the approved public Studio artifact-version contract (0.9.1 unless the
owner explicitly approves otherwise); superseded input 8e4e63ce declared 0.0.1,
while candidate ade89114 aligns the source manifest to 0.9.1. Keep the
tracked factory catalogue and media; Forge presets already compile into the
binaries via `crates/rizz-dsp/src/forge/presets/mod.rs`. When copying the
tracked factory tree, explicitly exclude `examples/factory/generate.py`,
`examples/factory/score.py` and `examples/factory/sound.py`. Do not copy style
generators/checkers/tests (`examples/styles/*.py` and
`examples/styles/dubstep/*.py`), other source generators, local renders,
caches or developer evidence. Mark repository-only references as such in
release copy; review Forge's development-preview wording and use the extracted
root as the example working directory.

Root `cargo about generate --workspace` does not cover the independent Rune
workspace or its pinned git dependency graph. Use the Release Engineering
proposal in `docs/changes/CR-draft-rune-notices.md`: independent
`docs/handoff/rune-about.toml`, reproducible
`docs/handoff/generate_rune_notices.py`, and extracted
`docs/handoff/check_rune_notices.py`. Generate separate Studio/Rune notices
for the real Windows target and merge or ship them beside the root notices. The owner has approved `clipboard-win 5.5.0` and `error-code 3.4.0`
under BSL-1.0. Include both crate notices and the full Boost Software License
1.0 terms; the clipboard archive lacks a LICENSE file, so use the exact
upstream license at the `.cargo_vcs_info` revision and retain its hash evidence.

## Affected crates and tasks

Desktop and CLI distribution (`studio`, `rizzdaw`, `rizzdaw-cli`), offline
documentation, factory browser, and the 0.9.1 release handoff. Versioning,
signing and publication stay with the integrator/owner.

## Compatibility impact

Mostly additive package contents. The removal of development-only factory
generator scripts changes payload composition but not application behavior;
those scripts are not runtime assets. No source, serialization or file-format
change; no persistence migration (R-FILE-04). Preserve `-NoticesOnly`.

## Checks to rerun

For a consolidated extracted-artifact verification run, use
`docs/handoff/verify_release_candidate.py` from the helper checkout:

```powershell
py -3 -B docs/handoff/verify_release_candidate.py <extracted-root> `
  --zip <exact-candidate.zip> `
  --output-dir <empty-evidence-dir-outside-extracted-root> `
  --source-revision ade891149c697030cdfde09803f814e01df3aea9 `
  --source-root <candidate-checkout> `
  --run-smoke --strict-warnings
```

Add `--old-cli <0.9.0-cli>` for the cross-version compatibility execution.
Add `--upgrade-project <project.rizz.json>` as well to verify cross-version
project-format upgrade and safe rollback: the new CLI writes a recipe-updated
sibling, both CLIs validate/compare it, the old CLI writes a rollback sibling,
and both CLIs validate/compare that result. The default recipe is a same-value
master-volume rewrite so user audio is not intentionally changed; a
release-specific recipe can be supplied to the underlying checker when needed.
The orchestrator requires an empty evidence directory outside the extracted root,
records per-step command/stdout/stderr logs, audits both archive and extracted
tree when `--zip` is supplied, builds/compares payload manifests, checks assets,
Rune notices and version consistency, and writes `release-verification.json`.
Smoke/compat/upgrade-rollback steps execute packaged binaries, so run them only
on a trusted extraction. The individual steps remain available when a narrower
diagnosis is needed:

1. Run `./scripts/check.ps1` and the full `./scripts/package.ps1` workflow
   from the release pin. Review licenses and archive contents. Extract to a
   fresh directory outside the checkout, preferably with spaces in its name.
2. From the checkout run `python3 -B docs/handoff/check_091_assets.py <extracted-root>`
   (Windows: `py -3 -B docs/handoff/check_091_assets.py <extracted-root>`).
   Use Python 3.10+. The root contains `docs/` and `examples/`. Exit 0 means
   the asset checks passed, 1 indicates asset failures, 2 invalid invocation.
3. Run `python3 -B docs/handoff/audit_release_tree.py <extracted-root-or-zip> --profile rizzdaw-0.9.1 --json <evidence-json>`
   (Windows: use `py -3 -B`).
   Exit 0 means the inventory/contamination audit passed. It must not report
   source generators, test tools, caches, credentials, developer paths,
   internal evidence trees or build artifacts. For 0.9.1 it also requires
   `SHA256SUMS.txt` and verifies row paths, completeness and every listed
   payload hash. Retain the machine-readable inventory, checksum findings and
   executable hashes with the release evidence.
4. Run `python3 -B docs/handoff/build_release_manifest.py <extracted-root-or-zip> --profile rizzdaw-0.9.1 --release-version 0.9.1 --source-revision <candidate-sha> --json <manifest-json>`
   (Windows: use `py -3 -B`). Retain the content-addressed manifest and its
   `payload_sha256` with the release evidence. The digest excludes archive
   timestamps and executable bits so independently produced archives and
   extracted trees can be compared byte-for-byte at the payload level. When a
   second archive, extraction or rebuild is available, compare their manifests
   with `python3 -B docs/handoff/compare_release_manifests.py <left-json>
   <right-json> --json <comparison-json>` (Windows: use `py -3 -B`) and retain
   the comparison report.
5. Run `python3 -B docs/handoff/check_rune_notices.py <extracted-root> --json <notices-json>`
   (Windows: use `py -3 -B`). Exit 0 requires nonempty regular LICENSE-MIT and
   LICENSE-APACHE files, a Boost/BSL notice section, attribution for
   `clipboard-win 5.5.0` and `error-code 3.4.0`, the complete canonical
   BSL-1.0 text after whitespace normalization, and all 17 workspace-inheriting
   Rune crates attributed in an MIT section containing `Copyright (c) 2026
   Anomaly`. Retain the machine-readable report with release evidence.
6. For a trusted extraction, run `py -3 -B docs/handoff/smoke_091_cli.py <extracted-root>`
   from the checkout with Python 3.12+ (extensible PCM support). This runs
   the asset checks and requires distinct desktop, CLI and Studio executables
   beside each other (x64 PE on Windows, executable x86-64 ELF on Linux). Retain
   all printed SHA-256 values. Header checks do not establish authenticity
   or launch the desktop. The smoke verifies the CLI version, 128 unique
   Forge presets including 48 macro presets, and `style --check` and
   `style --generate DIR --seed 7` for both directory packs. It checks
   generated clip timing and matching recipe actions (Glass Orchard: 3 clips
   over 4 bars; Pressure Lock: 47 over 64), without applying those recipes.
   It creates Prism Relay in a temporary profile outside the checkout and
   checks that planning leaves the song tree unchanged (including empty directories),
   the reopened instrument matches Apply, the source files are intact and
   64- and 4096-frame blocks produce identical stereo PCM distinct from
   the starter song. Retain the printed executable and audio hashes. Use
   `--expect-version 0.9.0` only for a pre-bump development build.
7. Smoke-test the desktop's factory samples, Forge audition and first-run
   creation without the source tree on the target.

The static asset checker covers 19 release-relevant guides and their direct inline local
links, including screenshots. It skips external URLs, anchors and developer
records under `docs/{changes,evidence,next-level}/`. It checks JSON structure
and 303 distinct factory paths against regular nonempty files, rejecting
traversal and linked components below the supplied root. It checks category
directories, suffixes, WAV/MIDI signatures and kit/project JSON shape for
200 samples, 20 loops, 50 MIDI files, 20 kits, 10 templates and 3 songs.
Use a stationary,
trusted extraction. It does not validate Markdown anchors, all legacy docs,
schema conformance, file hashes, media decoding, binaries or license coverage.
