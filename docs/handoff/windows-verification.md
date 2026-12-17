# Dedicated Windows verification for RizzDAW

**Decision · 17 December 2026**

Assign one agent to the native Windows verification queue on a **Devin Cloud
Windows VM**. The Windows integrator can keep working on the desktop and
release while the verifier builds pinned revisions, reproduces failures and
returns evidence. Release engineering and the shared Forge interface run in
parallel with separate responsibilities.

## Why separate verification?

The [Windows transport run](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7815732978)
needed a clean rebuild after unrelated process cleanup interrupted a compiler.
The [Forge MSVC run](https://github.com/mojomast/rizzdaw/pull/6#issuecomment-7815977755)
then caught a signedness mismatch that prevented the test binary from
building. A cross-build alone could not establish that the Windows tests ran.
Meanwhile, the [Save As check](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7815916280)
passed three scripted cases but still needed an interactive desktop.

A dedicated verifier gives each build one owner and isolates failures from
other work. The trade-off is VM time and a handoff per revision. Reuse
matching evidence and measure time to a useful result before adding capacity.

## Who owns what?

| Assignment | Environment | Delivers |
| --- | --- | --- |
| **Windows verification** | **Devin Cloud Windows VM** with native x64 MSVC | Independent builds, regression results, Windows package checks and minimal reproductions. Return fixes to the code owner. |
| **Release engineering** | A Linux cloud VM is suitable | Assemble the candidate manifest, compare versions, check the extracted payload, track missing evidence and prepare release notes. Send Windows execution to the verifier. |
| **Shared Forge interface** | Any VM the agent chooses | Reusable editor components and interaction tests for native Forge and the VST3. Record the OS, graphics backend and scale tested. |

The **Windows integrator** selects the release frontend and integration commit,
owns the Windows package build, physical playback and desktop checks, and
retains merge, tag and publication authority. The **Linux coordinator** owns
shared runtime coordination and native reference tests. The **plugin agent**
owns VST3 host integration, parameter IDs, automation gestures, state and
plugin parity tests. Follow [AGENTS.md](../../AGENTS.md) for path ownership
and change requests, including changes to packaging scripts and root files.

## How a Windows request moves

1. **Request.** Use the [coordination thread](https://github.com/mojomast/rizzdaw/pull/2)
   for integration work or the owning PR for a focused check. Link the
   original request when it crosses threads. Supply full commit IDs, the
   expected tree for a combined build if known, commands, features, fixture,
   acceptance criteria and any required hardware. Identify the fix owner.
2. **Claim.** Check for an active run or matching report before starting.
   Acknowledge the request on its thread with the assigned verifier and start
   time. Prioritize release blockers, then shared regressions, then exploratory
   work. If inputs change, record what the new request supersedes.
3. **Isolate.** Use a disposable checkout, fresh Cargo target, profile and
   fixture copies. Record HEAD and tree, all merge parents, Windows version,
   MSVC toolset, `rustc -vV`, features and relevant environment overrides.
   Check the pinned toolchain and Windows SDK. Bound build jobs to available
   memory. Stop only processes belonging to this job. Keep GPU snapshots
   serialized and leave reference images unchanged. Reserve quiet benchmark
   runs for a machine free of competing builds.
4. **Run and report.** Return the first actionable failure promptly. Distinguish
   a compile failure with zero executed tests from a failing test or broken VM.
   Preserve the original logs. After an infrastructure failure, retry in a
   clean target and link both attempts. A source fix gets a new revision and
   result. Never apply an unreported local fix to make the candidate pass.
5. **Close the loop.** Reply on the originating thread. The author fixes
   defects, the verifier reruns the affected checks, and the integrator
   evaluates the combined candidate. A passing branch check applies only to
   its tested inputs. Record untested hardware and interactive steps with a
   named owner. Keep credentials, private endpoints and local user data out
   of public evidence.

Use the [SPEC §10.5 handoff](../SPEC.md#105-handoff-format-every-task).
Include this compact summary with the full evidence.

```text
Request / owner / requested, started, reported times (UTC)
Source SHA(s) / tested tree / artifact SHA-256 / toolchain
Commands and exit codes / passed, failed, ignored, not run
First failure and reproduction / logs and checksums / prior attempt
Remaining manual checks / next owner / retest revision
```

## First assignments for 0.9.1

These are starting points. Check for a newer result on the owning thread
before repeating a run. The plugin and editor develop independently of the
desktop release unless the integrator includes them in its candidate.

### Windows verification

- Reconcile [the Forge MSVC fix](https://github.com/mojomast/rizzdaw/pull/6#issuecomment-7816235776)
  with the Windows integration revision named in the request. Record both
  parents and the resulting tree. On a tree containing the plugin, run
  `cargo test --locked` from `plugins/forge-vst3` under MSVC. Separately
  exercise the actual Windows bundle through scan, notes, automation and
  state reload. Report which host loaded it. A Linux module test cannot
  establish Windows loading.
- Check [the expanded transport cases](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7815896280)
  on their requested revision. Send device switching, playback and
  interactive project relocation to the Windows integrator if the VM cannot
  reproduce the conditions. Preserve them as open until verified.
- For the integrated candidate, run the repository gate from the root and
  record the separate fault-injection result. Focused tests alone do not
  clear the release.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1
cargo test --locked -p rizz-persist --features fault-injection
```

### Release engineering

- Reuse the [packaging change request](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7812672292)
  and [compatibility and clean-install checks](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7813490841).
  Confirm the frontend, build SHA, version and expected contents with the
  integrator. Coordinate with the existing package-check author before
  changing the same files.
- Inventory executables, guides, schemas, examples, presets and licenses.
  Have the verifier run the Windows CLI and compatibility checks from a
  fresh extraction outside the checkout. Tie the results to the exact ZIP
  checksum. Flag any missing inputs, failed checks or manual gaps in a
  single readiness report for the integrator.

### Shared Forge interface

- Agree on component paths and a first interaction with the native editor
  and [Forge plugin owner](https://github.com/mojomast/rizzdaw/pull/6).
  Start with one descriptor-driven control. Use the shared Forge parameter
  definition and patch state. Keep native draft, Apply and Undo behavior in
  the DAW adapter and host edit gestures in the VST3 adapter.
- Show the same key, range, default and value conversion in both consumers.
  Verify pointer and keyboard access, resizing and focus. If embedding is
  unavailable, label harness results separately and leave the live host
  check open. Coordinate shared API changes through the
  [Forge consumer agreement](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7813104900).
  Keep DSP, preset definitions and parameter IDs single-sourced.

## Review the decision

At the next release-candidate review, compare similar requests before and
after the split. Separate queue wait (request to start) from execution time
(start to first actionable report). Track duplicate runs, infrastructure
retries, VM minutes and time waiting on physical hardware. If manual checks
dominate, reserve desktop time with the integrator. More cloud workers alone
will not shorten that wait.
