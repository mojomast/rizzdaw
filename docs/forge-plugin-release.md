# Forge VST3 release packaging and validation

Status: draft release procedure. Forge is not yet release-approved. This file
defines how a candidate package is assembled and what evidence is required;
it is not itself compatibility evidence.

## Package contract

A candidate directory contains:

- `Forge.vst3/` with platform modules in the canonical VST3 architecture
  directories and `Contents/Resources/moduleinfo.json` matching the plug-in's
  Unicode-aware factory metadata;
- `LICENSE-APACHE` and `LICENSE-MIT` for Forge/RizzDAW;
- `THIRD_PARTY_LICENSES.md` generated with `cargo-about` or an equivalent
  reviewed license inventory;
- `manifest.json` with module hashes, architecture paths, source commit,
  notice hash and caller-supplied validation metadata;
- zip and tar.gz archives of that exact staging tree.

The packager never builds a module implicitly and never treats compilation,
bundle layout or a hash match as host compatibility. Modules must be supplied
explicitly so the builder can distinguish debug, release, GNU and MSVC
artifacts.

## Assembly

From the integrated repository checkout:

```sh
cd plugins/forge-vst3

# Build the exact reproducible Linux module in a private temporary directory.
# Do not use a predictable shared path for this artifact.
module_dir=$(mktemp -d "${TMPDIR:-/tmp}/forge-release.XXXXXX")
./scripts/reproducible-build.sh "$module_dir/libforge_vst3.so"

# Generate release evidence while executing external hosts against that exact
# distributable module instead of the normal cargo-built artifact. Debug full
# suites write forge-parity-report-debug.json and must not overwrite this file.
FORGE_VST3_LINUX_MODULE="$module_dir/libforge_vst3.so" \
  FORGE_PLUGINVAL=/path/to/pluginval \
  cargo test --locked --release machine_readable_parity_report -- --nocapture

# Package the exact reproducible module and the report just written.
python3 package.py \
  --linux "$module_dir/libforge_vst3.so" \
  --parity-report target/forge-parity-report.json
```

Windows modules must come from the authoritative Windows/MSVC validation
environment. A `x86_64-pc-windows-gnu` compile may be used only as
compile/export plumbing evidence, never as the release-compatibility claim.
When a validated DLL is available, add it explicitly:

```sh
python3 package.py \
  --linux target/release/libforge_vst3.so \
  --windows /path/to/validated/forge_vst3.dll \
  --parity-report target/forge-parity-report.json
```

The output defaults to `target/forge-vst3-dist`. The script refuses to replace
a non-generated output directory unless `--force` is given, refuses final
output symlinks, builds in a temporary sibling directory and restores the prior
generated output if replacement fails.

## Manifest interpretation

`validation.status: caller_supplied` means the packager copied and hashed a
parity report; it does not prove that report is fresh or was produced on the
release machine. Check at least:

- `validation.report_source_commit`;
- `validation.source_commit_matches_package`;
- `validation.audio_comparison_count`;
- module `sha256`, `bytes`, `architecture` and `bundle_path`;
- `third_party_notices.sha256` and `source`.

A commit mismatch is not automatically fatal for docs-only later commits, but
the release manager must understand and record the reason. For a release
candidate, regenerate the report and package at the exact candidate commit.

## Current development-machine performance baseline

These measurements come from the exact `55fdc141` Linux release parity report.
They execute the compiled VST3 ABI at 48 kHz in 1024-frame blocks, use the
minimum process time of three repetitions after 64 warmup frames, and express
realtime CPU as process time divided by rendered audio duration. They are a
development-VM lower-bound regression baseline, not a target-machine realtime
guarantee.

| Factory preset | 1 voice | 8 voices | 16 voices | 32 voices |
| --- | ---: | ---: | ---: | ---: |
| Wobble 1/8T | 1.57% | 5.61% | 10.53% | 19.94% |
| Rubber Boot | 1.64% | 6.47% | 12.07% | 23.33% |
| Dry Clutch | 1.61% | 6.34% | 11.82% | 22.92% |
| Cloud Map | 2.19% | 10.35% | 19.86% | 38.62% |
| Green Marble | 1.60% | 6.09% | 11.29% | 21.69% |
| Onramp | 2.10% | 10.33% | 20.13% | 39.15% |
| Bubble Jet | 1.67% | 6.50% | 11.96% | 23.26% |
| Flash Flood | 2.05% | 6.90% | 12.25% | 23.35% |

The same report's adapter/shared comparison measured median adapter overhead
of 78.42 ns/sample (plugin minimum 667,395 ns versus shared Forge minimum
526,639 ns for a 2048-frame block). These rows must be regenerated at the
exact release-candidate commit and on target machines before release approval.

## Required release gates

A release candidate must not ship until all applicable rows are green:

| Gate | Required evidence |
| --- | --- |
| Shared architecture | no copied Forge DSP/preset implementation in adapter crates |
| Linux harness | full `forge-vst3` suite with actual `.so` load and bitwise parity |
| External validator | pluginval strictness 5 executed against the actual release module |
| Native host | RizzDAW scans and renders the compiled VST3 through its host path |
| Windows | MSVC build, actual DLL load, pluginval/host matrix and timing evidence |
| State/automation | complete session restore, preset replacement, dense automation and drift matrix |
| Realtime | no audio-callback allocation/lock/I/O violations in harness coverage |
| Performance | release build measured on target machines, not only a development VM |
| Licenses | generated third-party notices shipped and hash-recorded |
| Packaging | correct architecture layout, module hashes and non-destructive replacement behavior |
| Editor | shared professional editor embedded and validated in named hosts |
| Documentation | install, upgrade, known-limitation and rollback notes finalized |

macOS requires its own module, signing/notarization decision, host validation
and package layout before it can be listed as supported.

## Install locations

After release approval, install the entire `Forge.vst3` directory, not just
the inner binary:

- Windows: `C:\Program Files\Common Files\VST3\Forge.vst3` for system-wide
  installation, or `%LOCALAPPDATA%\Programs\Common\VST3\Forge.vst3` for
  one user where the host scans the user location;
- macOS: `/Library/Audio/Plug-ins/VST3/Forge.vst3` system-wide or
  `~/Library/Audio/Plug-ins/VST3/Forge.vst3` for one user;
- Linux: `~/.vst3/Forge.vst3` for one user, or the distribution-appropriate
  `/usr/lib/vst3`, `/usr/lib64/vst3`, `/usr/local/lib/vst3` or
  `/usr/local/lib64/vst3` location.

Rescan plugins in the host after replacement. Keep the prior generated package
until the host validates the replacement.

## Upgrade and rollback procedure

Upgrades are not approved while Forge remains pre-release. Once a candidate is
approved, use this order:

1. Record the current installed `Forge.vst3` directory hash/manifest and copy it
   to a versioned backup location outside the scanned plug-in directory.
2. Close or stop the host audio engine before replacing the bundle. Do not
   overwrite a bundle while a host has it loaded.
3. Install the complete replacement `Forge.vst3` directory, then rescan or
   restart the host.
4. Validate the exact replacement in the host before opening important sessions:
   scan identity/class ID, instantiate, render live MIDI, restore a saved
   session, verify factory preset selection and compare the packaged manifest
   hash with the release record.
5. If validation fails, remove the replacement, restore the backed-up bundle
   exactly as a directory, rescan/restart and record the failing host, module
   hash, report hash and session-state symptoms. Do not edit files inside an
   installed bundle as a repair mechanism.

A rollback is valid only when the restored directory is the complete prior
bundle. Mixed old/new architecture modules are not a supported rollback state.

## Known pre-release limitations

These limitations must appear in release notes until the corresponding gate is
closed:

- Windows MSVC/cloud VM execution has passed scoped validation, but signing,
  non-cloud target-machine performance, full interactive DAW use and installer
  packaging remain independent owner gates; GNU cross-compilation is
  compile-only plumbing evidence.
- macOS is not built, signed, notarized or validated.
- Commercial/full interactive DAW validation beyond pluginval, the Steinberg
  validator, Carla, the scripted REAPER harness, the embedded harness and
  RizzDAW's native host path is incomplete.
- The shared Forge editor and preset browser are embedded with Play, Filters,
  Oscillators, Modulation, Voice, Perform, Audition and Output pages. REAPER
  7.86 Linux evidence covers scripted XTEST input reaching the real native X11
  editor during MIDI playback, factory-browser preset selection, rotary editing,
  editor close/reopen, host-originated movement, save/reopen recall and
  byte-identical repeat renders. That evidence uses scripted synthetic XTEST
  input plus REAPER's dummy Linux audio path, not manual or acoustic validation.
  Native Windows has bounded MSVC attach/size/remove probe evidence, not a
  completed physical interactive host pass. Wayland-native, macOS native-view,
  full manual multi-control editing, interactive keyboard traversal in every
  host and non-X11 Linux platform input remain incomplete. The first Linux X11
  text backend estimates text width because the minimal core-X11 GC rasterizer
  has no exact font metrics; it preserves the single-byte ISO-8859-1 core-font
  repertoire and substitutes explicit ASCII approximations for other Unicode
  punctuation rather than providing a full Unicode font stack. Real-host
  keyboard input remains host-dependent:
  Carla/JUCE keyboard delivery has been inconsistent, so adapter-level keyboard
  coverage must not be represented as complete interactive keyboard validation.
- Factory-program automation exposure is withdrawn: direct/manual program
  selection, stable IDs, program-list exchange and state recall remain
  validated, but the factory-program parameter is not host-automatable. Old
  saved host lanes are compatibility input at best; in the REAPER Linux harness
  a real pre-upgrade lane is unavailable on reopen, dropped by save-copy and
  inert in offline render, while direct manual program selection recovers the
  intended preset exactly. If another host still emits lane values, replacement
  remains queue-only/eventual and no deterministic offline-render timing is
  promised. REAPER Linux evidence is documented in the integration contract.
- The complete multidimensional parity matrix is still expanding; note
  expression, MPE/per-note controllers, MIDI reset-all-controllers CC121
  (pending an appended host action parameter and owner-reviewed reset
  semantics), structural continuous patch automation and broader
  modulation/transport combinations are not release-complete.
- CLAP is planned but not implemented; VST3 evidence must not be presented as
  CLAP evidence.
