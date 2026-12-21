# RizzDAW 0.9.1 · ownership and handoffs

Linux maintains this map on `task/091-team-handoff`. Initial snapshot:
2026-12-17 UTC. [Owner decision and procedure][guide] · [transition thread][team] ·
[development][overall] · [Forge integration][plugin]. Check the originating
thread for newer pins, claims and results. This document indexes requests;
it is not a second queue.

## Accountable writers

| Role | Component and decision | Transfer status |
| --- | --- | --- |
| [Linux coordinator][linux] | Audio engine, DSP, shared runtime and controllers, project model, persistence, native reference tests, Linux integration, worker assignments and cross-component review | Active |
| [Windows integrator][windows] | Rune shell, Arrange including track headers and [bottom inspector][inspector], Notes, chrome, docking and platform behavior; interactive and physical checks; frontend, candidate, Windows package and publication decisions | Active |
| [Forge Plugin][adapter] | `plugins/forge-vst3`, ABI, event translation, lifecycle, parameter IDs, host automation and state, editor embedding, RT and parity tests, future adapter architecture | Active |
| [Windows Verification][verifier] | Routine isolated MSVC runs, reproductions, combined candidates, real Windows plugin and installed-package checks, evidence returned to owners | Active; claimed [Forge MSVC][forgeclaim] and [transport][transportclaim] |
| [Release Engineering][release] | Manifest, dependencies and notices, compatibility and installation planning, release notes, distribution requirements including separate Forge package, readiness report | Active; [package CR and three checkers transferred][transfer] |
| [Shared Forge Interface][interface] | Reusable visuals and interactions, parameter controls, oscillator/table/filter/envelope displays, modulation feedback, presets and macros, accessibility and scaling | Active; [first component boundaries agreed][control] |

All six roles acknowledged on the linked threads. For an
active edit, name the path, writer, branch, base, intended change and handback
point. One writer per component. Confirm shared changes on [#2][overall] and
[#6][plugin] before implementation. Use [change requests](../changes/README.md)
for frozen contracts, root files and scripts. The owner initiates new agents.

### Temporary workers

Linux owns review and corrections through handoff. Local verification pins
below are not requests to build unpublished commits.

| Worker | Last assignment | Handoff |
| --- | --- | --- |
| Audio | Preserve prepared Play/Seek through save completion, `apps/rizzdaw/src/audio*` | Released. Published `4fb31c19` over transport + Save As. Linux 3/3 and [MSVC 3/3][saveplay]. Separate page-failure retry tests `9d8cf0bc` returned to Linux. |
| Effects | Package checkers and package CR | [Published `3c96efe3`][assets] on `task/091-package-assets`; transferred to Release Engineering. |
| Studio | Rune Forge pedal, Matrix selectors, Sound focus and labels | [Released to Windows](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7818063835) at `e6274e3e`. The original wheel harness bypassed the handler before resize. Real dispatch, Return and seven 24-stop cases passed on `5b9f46a3` with the draft. See handback for the debug warning and parser replay. |
| Durability | Concurrent Project/Collect save conflict and recovery origin | Released to Linux. Both sibling-writer controls failed at `0b78a925` and passed at `4f2e6d79`. Delivered-media recheck and autosave origin follow-ups are in Linux verification. |

## Integration baselines

| Purpose | Branch or tag | Revision |
| --- | --- | --- |
| Compatibility control | `v0.9.0` | `745e4ab7b9a8dacdb54354b0b149d28aeaf4f8f8` |
| [Published Linux gate][preview] | `preview/next-level-nl1` | `405340f3e6e8101263a3b70c8591ad6bb5bd4bd8` |
| [Claimed Windows Rune baseline][rune] | `task/windows-rune-nl1` | `df0d39e4c9ae7bb1f5e9a11b1ce319fc20625e7d` |
| [Later Rune chrome][chrome] | `task/windows-rune-nl1` | `a34b131601e7d384f45b0fe64a25f3b8f5f505a0` |
| [Native Forge dock][dock] handed back to Windows | `task/rune-forge-draft` | `e6274e3e4b95b87cd28d2a8b9fb4051979b12862` |
| [Plugin runtime and adapter][fix] | `task/forge-plugin` | `55e9e687bc6f0de7fa3784b283bcf83bf7a26fb5` |

The upstream ownership snapshot still says "No RC selected"; for release
dispatch that line is superseded by the RC3 synchronization addendum below.
Verify the candidate Windows names; do not assume Rune, VST3, experimental
optimizations or NL2 branches ship. Linux preview passed
43 stages; [seven Windows GPU differences][gpu] are still open. Preserve
reference images, historical renders, routing v1, Inspire and saved projects.
Keep other genres deferred. Use Pressure Lock as the production fixture.

## Windows Verification → return to the originating request

Check with Windows for live VM sessions, targets and matching reports before
claiming work. Use [the procedure][guide]: UTC request/start/first report,
parents, actual HEAD/tree, artifact SHA-256, OS/SDK, toolchain and flags,
commands/exits, pass/fail/ignore/not-run, logs and checksums. Separate queue
wait from execution, retries and hardware wait. Use disposable worktrees,
fresh profile, target and fixture copies. Never interrupt another build or
clean its target. Preserve failed attempts. Serialize GPU tests and benchmark
only on an idle host.

1. [Forge MSVC][fix] (Plugin owns adapter fixes, Linux shared runtime review).
   For the claimed `df0d39e4` and `55e9e687` pins, `git merge-tree --write-tree`
   yields `5ce1ce767283b2545393d75d69a71e96b539ece3`. The later DSP change
   `99318803` was [reverted at `9b1238db`][revert]. [Linux owns shared clock
   review and fixtures][clock]. Preserve the [29/29 MSVC result and separate
   Windows DLL tests][dll]. The Windows report overstates Cargo coverage:
   three Linux-only tests did not run there. Live DLL automation and Windows
   pluginval remain open. No repeat of this run. It supersedes the earlier
   `a1127caa` proposal for unclaimed runs. Keep [six E0308s, zero executed][msvc]
   at `42b03652`. From `plugins/forge-vst3`, run `cargo test --locked` with
   default features on MSVC. Separately scan and load the actual bundle in
   a named Windows host, play notes, automate and reload state. Report missing
   coverage explicitly. Cross-compilation and Linux module loading are separate.
2. [Transport][transport] (Linux), `task/091-transport-recovery`
   `3c40147587ab542ff9183dd1e73e3717b0cb7f62`, tree
   `c71047bbb7a752ba1351964e516003243e95a849`. Default features, fake backend:
   `cargo test --locked -p rizzdaw --lib -- audio::tests::replacement:: paged_fallback_coalesces_slow_resample_and_rechecks_latest_rate --test-threads=1`.
   [17/17 passed on MSVC][transportresult] including Stop during delayed recovery and a later Play.
   [Earlier 13 passes][oldtransport] do not cover this pin. Reuse the [3/3
   Save As result][save] at `bcaeda37fe6094c17160997471f6858061c53f94`.
3. For the selected combined candidate, run `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1`
   and separately `cargo test --locked -p rizz-persist --features fault-injection`.
   Report installed-package evidence against the exact ZIP below.

**Windows integrator retains manual checks.** Switch 48 → 44.1 → 48 kHz
from tick 960 at 120 BPM, Stop during verification and after playback,
seek, restart, lose/reconnect; record negotiated frames/rates for ordinary
and paged playback. Move an authored Forge project, trusted-open, Save As,
edit/Apply, Undo/Redo, save and reopen. Repeat with Collect, originals offline.
Check ordinary print playback and trusted editing. Verify actual display
scaling, multi-monitor, floating/redocked windows and Pressure Lock listening.

## Release Engineering → one readiness report for Windows

- [Package CR][assets], `task/091-package-assets`
  `3c96efe341df55b72b0732dbd0b4313ab8b87584`: take the CR and
  `docs/handoff/{check_091_assets,smoke_091_cli}.py` on your branch.
  Reconcile the proposed additions with the actual copy list, notices and
  version. Confirm both executables, factory media, screenshots, 14 additional
  guides, six schemas, Prism Relay and both existing style folders. Check
  repository-only instructions and exclude generators, caches and renders.
- [Compatibility][compat], `task/091-project-compat`
  `844703e15c632d7dabd25f36e5a070ba52aa088c`: take
  `docs/handoff/check_091_compat.py`. Keep the old and new binaries on the
  same host. Preserve both containers, opaque data and exact edit refusals.
  Compatibility prints do not guarantee old-reader support for all new routing
  or devices.
- Obtain the integrator's frontend, build SHA/tree, version, features, ZIP
  and checksum. From a checkout containing the reviewed scripts, ask Windows
  Verification to run the following with Python 3.12+, a fresh extraction
  outside the repo, the old CLI and a new evidence directory:

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath $zip,$old
$candidate = Join-Path $package 'rizzdaw-cli.exe'
py -3 -B -W error docs/handoff/smoke_091_cli.py $package
if ($LASTEXITCODE) { throw 'Package smoke failed' }
py -3 -B -W error docs/handoff/check_091_compat.py $old $candidate (Join-Path $package 'examples') $out
if ($LASTEXITCODE) { throw 'Project interchange failed' }
Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $out 'manifest.json')
```

Require actual version 0.9.1. Retain executable hashes and desktop launch
evidence separately. Linux pre-bump controls: 52 CLI calls, 14 exact WAV
pairs and four edit refusals, manifest SHA-256
`f23c027a94369a7251f1c7b3a564d76b6b0c5c2fc016ece46a3c4c0357f9bb85`.
The revised checker rejected missing desktop and wrong version. With an
explicit 0.9.0 override, a disposable 512-file staging with archived Linux
binaries passed 128 presets/48 macro presets, styles (3 and 47 clips),
Prism plan/Apply/reopen and identical 384,000-frame PCM at blocks 64/4096.
Staging log SHA-256 `1b787820540e6014c1f643badded8e0f9050851d6df74fc9094c855f9677a3cc`.
This is checker evidence only. Track independent Forge notices, bundle layout,
validation and platform gaps from the [plugin contract][contract] separately.

## Shared Forge Interface → first shared control

Use the [combined Rune source][source] for the host example and the
[shared consumer agreement][gate]. On `task/forge-shared-ui` from `df0d39e4`,
Interface is the sole writer for `crates/rizz-vm/src/forge/control.rs`, its
tests in `forge/tests.rs` and the module export in `forge.rs`. Agree adapter
paths before editing. Reusable visuals and interactions belong to Interface;
Windows owns Rune shell and docking integration. Linux holds the current
`experimental/rune/src/studio/forge.rs` and `forge/` follow-up through its
verification. Split host wiring from reusable controls by agreement. Keep
the common model framework-free; no SDK, window or DAW project dependency
in the reusable parameter control.

1. Start with `osc1.pos`: `crates/rizz-dsp/src/forge/params/catalog.rs`
   defines linear ratio 0…1, default 0. Read the descriptor; compare the
   same key, units, range, default, reset and 0.62 round-trip in each consumer.
   Plugin owns stable ID `0x46470003`. Do not derive IDs from display order.
2. Use `crates/rizz-vm/src/forge.rs` (`Draft`, `Action`, `Target`, `Request`)
   and its analysis/modulation modules. Keep validation, stable target identity,
   semantic mutations and history in shared controllers. Show measured base
   and effective values, depth, polarity, normalized range and units through
   bounded telemetry. Native draft: Cancel discards; Apply verifies one reprint
   and one undo; failures retain edits. Block conflicting replacement.
3. Plugin provides a binding contract and harness for gestures, parameter
   synchronization, live patch/preset changes, UI/audio handoff, parenting,
   resize and DPI. Keep generic controls available. Label harness and embedded
   results separately. One DSP, descriptor registry, preset bank, shared patch
   format and `ForgeNode` runtime. Linux coordinates `forge_node.rs`; keep the
   conflicting V13 experiment and unreviewed changes out of joint builds.
4. Test pointer → keys, reverse and forward traversal, Enter activation,
   Space transport, clipped ancestors, resize and reset. Record OS, graphics
   backend, logical dimensions and scale. Limit the **entire Arrange window**
   to 24 stops including docks, both history actions and multi-track headers.
   Use roving focus with visible active descendants; do not hide controls from
   keyboard users to meet the count. Check fresh profile, 910×512 and 640×400.

Linux checks headless `cargo test --locked -p rizz-vm --no-default-features --lib forge`,
shared runtime and the plugin's parity suite on a clean combined commit.
Record missing/skipped checks, host and module identity, and retest changed
inputs. Incomplete M1 evidence cannot establish complete parity.

## Release Engineering synchronization addendum — 2026-12-17

This copy is refreshed from `task/091-team-handoff`
`b626df78740c6bcfbfdd45773c5ffe8dc90031c9`. It remains an index, not a
dispatch queue: current release execution is coordinated on [#2][overall]
and the authoritative ownership map is the branch document linked above.

Current release facts supersede older local leases in the historical
snapshot:

- Active RC3 candidate: `ade891149c697030cdfde09803f814e01df3aea9`, tree
  `0791f229611c7080d7b42bb38e301d26bf5cb711`, declared in [PR #2
  `7821762553`](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7821762553).
  `8e4e63ce` is superseded diagnostic/pre-correction evidence only.
- Reported rc3 ZIP: SHA-256
  `A26624F1B8CCE82BCA3B6CC6E2D31ABD1AACA3DCF042D1EA70DD942A6AC20EF3`,
  reported in [PR #2 `7821837062`](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7821837062).
  Independent artifact verification still needs the exact ZIP or an
  explicitly distinguished rebuild; reported hashes are not independent
  evidence.
- Windows Verification claimed the authoritative exact-pin gate in [PR #2
  `7821899816`](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7821899816).
- BSL-1.0 owner approval is recorded on PR #9, so license implementation is
  notice generation/integration/verification rather than a pending policy
  decision.
- The Windows integrator's desktop usability sprint is explicitly separate
  from immutable RC3 verification in [PR #2
  `7822158205`](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7822158205).
- `4fb31c19` and the other temporary-worker revisions in the snapshot are
  historical handoff evidence, not live leases or release-dispatch targets.


[guide]: https://github.com/mojomast/rizzdaw/blob/23ace27e9bb7c2f52fcb9fc8d65970cfefa3d063/docs/handoff/windows-verification.md
[team]: https://github.com/mojomast/rizzdaw/pull/7
[overall]: https://github.com/mojomast/rizzdaw/pull/2
[plugin]: https://github.com/mojomast/rizzdaw/pull/6
[linux]: https://github.com/mojomast/rizzdaw/pull/7#issuecomment-7816351101
[windows]: https://github.com/mojomast/rizzdaw/pull/7#issuecomment-7816380626
[adapter]: https://github.com/mojomast/rizzdaw/pull/7#issuecomment-7816369447
[preview]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7793563576
[gpu]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7796823458
[rune]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7815673658
[dock]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7814624255
[fix]: https://github.com/mojomast/rizzdaw/pull/6#issuecomment-7816337608
[msvc]: https://github.com/mojomast/rizzdaw/pull/6#issuecomment-7815977755
[transport]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7815896280
[oldtransport]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7815732978
[save]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7815916280
[assets]: https://github.com/mojomast/rizzdaw/blob/3c96efe341df55b72b0732dbd0b4313ab8b87584/docs/changes/CR-draft-091-package.md
[compat]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7813490841
[contract]: https://github.com/mojomast/rizzdaw/blob/55e9e687bc6f0de7fa3784b283bcf83bf7a26fb5/docs/forge-plugin-integration.md
[source]: https://github.com/mojomast/rizzdaw/tree/df0d39e4c9ae7bb1f5e9a11b1ce319fc20625e7d/experimental/rune/src/studio
[gate]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7813104900
[inspector]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7816541388
[verifier]: https://github.com/mojomast/rizzdaw/pull/7#issuecomment-7816604724
[forgeclaim]: https://github.com/mojomast/rizzdaw/pull/6#issuecomment-7816605423
[transportclaim]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7816605072
[release]: https://github.com/mojomast/rizzdaw/pull/7#issuecomment-7816549429
[transfer]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7816602685
[interface]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7816542781
[control]: https://github.com/mojomast/rizzdaw/pull/6#issuecomment-7816602815
[chrome]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7816509366
[saveplay]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7816987998
[transportresult]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7816868169
[dll]: https://github.com/mojomast/rizzdaw/pull/6#issuecomment-7816857210
[revert]: https://github.com/mojomast/rizzdaw/pull/6#issuecomment-7816897178
[clock]: https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7816911990
