# Forge VST3

Isolated plugin workspace. The crate consumes `rizz-dsp` and `rizz-engine` by
path and does not add plugin-format dependencies to the native DAW workspace.
Host-neutral patch/session/render-generation, lane and automation machinery
lives in `rizz-engine::forge_live`; this crate is the thin VST3 ABI adapter.

Build on Linux:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --locked
install -Dm755 target/debug/libforge_vst3.so \
  target/Forge.vst3/Contents/x86_64-linux/Forge.so
```

A Linux cross-compile build can stage the unverified Windows binary with:

```sh
cargo build --locked --target x86_64-pc-windows-gnu
install -Dm755 target/x86_64-pc-windows-gnu/debug/forge_vst3.dll \
  target/Forge.vst3/Contents/x86_64-win/Forge.vst3
```

The package is a real VST3 bundle only when the shared object is installed in
that directory layout. Windows uses `Contents/x86_64-win/Forge.vst3`.

Reproducible Linux release module build:

```sh
scripts/reproducible-build.sh
```

The helper writes `target/reproducible/libforge_vst3.so` by default so the
artifact cannot be mistaken for Cargo's normal `target/release` output. It
requires a clean committed checkout, archives exact `HEAD` into the fixed
Linux-only workspace `/tmp/forge-vst3-reproducible-build`, uses a fixed logical
cargo-home symlink, and remaps embedded source paths to stable logical prefixes.
It removes builder-specific checkout/account paths from the module;
it does not make a Windows/MSVC module bitwise identical to a Linux module and
it is not host validation.

Package assembly:

```sh
python3 package.py \
  --linux target/debug/libforge_vst3.so \
  --windows target/x86_64-pc-windows-gnu/debug/forge_vst3.dll \
  --parity-report target/forge-parity-report.json
```

Either module may be omitted. The script writes `target/forge-vst3-dist/` with
`Forge.vst3`, licenses, module hashes, `THIRD_PARTY_LICENSES.md`, a manifest
and deterministic zip/tar archives. The format-version-2 manifest records
logical rather than builder-local paths and uses the commit/`SOURCE_DATE_EPOCH`
timestamp; volatile validation-report hashes and paths are kept in the adjacent
`validation-evidence.json`, outside the deterministic manifest and archives.
It generates the dependency notices with `cargo-about` when available; use
`--third-party-notices` to supply a pregenerated `cargo about` document instead.
It checks platform magic, machine architecture and required exported-entry
strings, but packaging is not host compatibility evidence; use fresh validation
evidence and the Windows MSVC/actual-host pass before release.

Validation:

```sh
cargo test --locked
# Optional independent validator integration on Linux:
FORGE_PLUGINVAL=/path/to/pluginval FORGE_VST3_VALIDATOR=/path/to/validator FORGE_CARLA_DISCOVERY=/path/to/carla-discovery-native FORGE_CARLA_SINGLE=/path/to/carla-single FORGE_REAPER=/path/to/reaper   cargo test --locked
cargo clippy --locked --all-targets -- -D warnings

# Release-profile parity evidence and validator coverage:
FORGE_PLUGINVAL=/path/to/pluginval \
  cargo test --locked --release machine_readable_parity_report -- --nocapture
python3 package.py \
  --linux target/release/libforge_vst3.so \
  --parity-report target/forge-parity-report.json
```

The unit suite includes a host-ABI harness that rebuilds and `dlopen`s the
actual shared object, renders canonical Forge audio through the exported VST3
factory, checks bitwise parity with `ForgeNode` (including host project
position and sample-offset cutoff automation), exercises self-contained
session restore, invalid-state rejection and harness-level standard
`.vstpreset` component/controller-container exchange (including the checked-in
Linux-authored `fixtures/preset-exchange/rain-chain-linux.vstpreset` and
`fixtures/preset-exchange/flood-lock-legacy-linux.vstpreset` artifacts),
immutable nonautomatable factory program-list selection plus compatibility-tolerant
queue-only program preparation on the bounded control worker,
uniform and irregular block sizes, note IDs and event ordering,
sustain, all-notes-off/all-sound-off behavior, pitch bend, host tempo,
sample-rate changes, offline mode, multiple instances, an allocation guard
and a real render through RizzDAW's native VST3 instrument host.

The suite writes `forge-parity-report.json` in the active Cargo target directory (respecting `CARGO_TARGET_DIR`), a machine-readable
registry/preset/parity/performance report. In release profile it also measures
a deterministic spread of factory presets at 1/8/16/32 input voices through the
actual VST3 ABI: three repetitions at 48 kHz after a 64-frame note-on warmup,
reporting minimum ns/sample and estimated one-core realtime CPU percentage.
These are local lower-bound baselines for regression comparison, not
target-machine real-time guarantees. Compatibility entries distinguish compiled harness coverage
from filtered/not-run coverage; when `FORGE_PLUGINVAL` and/or
`FORGE_VST3_VALIDATOR` are set the report executes those external validators
and records independently observed pass/fail evidence rather than inferring
execution from the environment variables. The Steinberg validator path is the
`validator` binary built from the official VST3 SDK validator sample. When the
two Carla variables are set, the report also records third-party host discovery
metadata and a five-second Carla single-plugin dummy-engine activation smoke;
Carla evidence is host smoke coverage, not full DAW session validation. Setting
`FORGE_CARLA_EDITOR_INPUT=1` additionally runs
`scripts/carla-editor-input.py`, which verifies canonical wheel, keyboard and
Shift-fine drag movement of the visible native `osc1.pos` control in
Carla-saved VST3 state and cropped editor captures. Keyboard delivery remains
host-dependent and is recorded without treating nondelivery as coverage. The
Linux harness isolates Carla on a private Xvfb display and keeps a live
atom-priming client for standard window-manager atoms that Carla/JUCE expects;
the input events remain synthetic XTEST injections into the real host/editor,
not user interaction.
When
`FORGE_REAPER` points at a locally authorized REAPER Linux installation or
evaluation executable, `scripts/reaper-smoke.sh` additionally instantiates the
VST3i in that unmodified third-party DAW, saves/reopens default and altered-state
projects, verifies portable recipe/session state plus recall of all seven first-
phase stable scalar IDs (including `osc1.pos` at 0.62), loads the checked-in
`rain-chain-linux.vstpreset` and legacy-authored
`flood-lock-legacy-linux.vstpreset` through REAPER's documented full-path
`TrackFX_SetPreset` API. `Rain Chain` must expose host-saved `Rain Chain` state
plus PCM byte-identical to exact session-state restoration; legacy `Flood
Lock` must render PCM byte-identically to both exact and legacy `Flood Lock`
session-state restoration. Both are scripted API ingestion, not manual
preset-browser UI validation. The harness then selects `Rain Chain`
directly through the host-visible factory-program parameter, verifies that the
nonautomatable factory-program parameter exposes no new REAPER automation lane,
that an archived pre-upgrade legacy lane is unavailable on reopen, dropped by
save-copy and inert in offline render, and that direct manual selection
recovers `Rain Chain` exactly without resurrecting the lane. It restores
injected exact and legacy `Flood Lock` session fixtures plus an injected exact
`Rain Chain` fixture, injects malformed/future-version/duplicate-key/recipe-
mismatched negative state payloads that must reject without partial restore,
and offline-renders non-silent 48 kHz stereo audio, plus independent 44.1,
88.2, 96 and 192 kHz projects whose exact WAV rate/frame shape and non-silent
output validate real host processing outside the baseline rate;
repeat renders must be PCM-identical, direct `Rain Chain` program recall must
be PCM-identical to the canonical exact fixture render, and simultaneous
automation-lane rendering of all seven exposed scalar controls must be
PCM-identical to direct host control and repeatable across offline bounces
while materially differing from default. Maximum positive and minimum negative MIDI pitch-bend
messages before note onset must render PCM-identically to direct host Pitch
Bend control at normalized 1.0 or 0.0 while materially differing from
center/default.
Maximum mod-wheel CC1, channel-pressure and sustain CC64 messages before note
onset must likewise render PCM-identically to a custom patch state whose stored
host wheel, pressure and sustain controls are normalized 1.0 while materially
differing from center/default, both simultaneously and in separately isolated
per-controller project pairs. MIDI all-notes-off CC123 during the note must
render PCM-identically to a reference project whose note ends at the same
project time, while all-sound-off CC120 must match the full-note render before
the trigger and become silent after it. The same real host is run at portable
`ui_scale` 1.0 and 1.25 with a floating editor; the plugin's native child
geometry must scale exactly from 1280x720 to 1600x900. A dedicated A1.1 probe
also starts MIDI playback in REAPER's isolated dummy-audio configuration,
closes/reopens the editor during playback, drags the visible `osc1.pos` rotary
to 0.62 through scripted XTEST pointer input, verifies host-originated
0.62→0.40→0.62 movement visually, and requires save/reopen offline renders to
be PCM-byte-identical while differing materially from the default-position
render. Exact/legacy restoration must be
PCM-identical to each other, and restored-state comparisons must materially
differ from the default render.
REAPER is optional operator-supplied validation tooling, never a build/runtime
dependency or distributed artifact.

Portable session exchange fixtures live in `fixtures/portable-state/`:
byte-exact positive exact/legacy sessions for all 128 factory presets and 48
recipe identities, a machine-readable cross-version matrix, and negative
rejection fixtures. Validate them with:

```sh
cargo test --locked portable_state_fixture_matrix_matches_live_behavior -- --nocapture
```

The fixture README documents consumer rules and the intentional regeneration
procedure. Do not edit or reformat state files by hand.

See `../../docs/forge-plugin-integration.md` for the architecture and parity
contract. The integration document is normative for stable parameter IDs.
