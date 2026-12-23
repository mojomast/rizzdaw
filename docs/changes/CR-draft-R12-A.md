# R12-A · Reopening Granular work

**Status:** Draft, 2026-12-23. Kyle decision pending. No schema change in the Round 12 print implementation.

## Reason

The [Round 11 musician evaluation](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7987505649) could audition a source but could not complete a print. Discovery and offline delivery are addressed by A1–A5. Reopening an authored instrument requires a separate decision under R-FILE-04 and R-RT-01/02.

## Old behaviour

Studio stores ordinary audio on a new track. An optional donor region remains independently editable; the renderer consumes the WAV and never schedules the donor through the grain voice. Local sound presets store five values. The current plucked-string storage contract has no slot for this synthesis recipe.

## New behaviour

**Recommended first decision: versioned, re-editable print recipe.** Keep the verified WAV authoritative for playback. Associate its identity with a versioned source media identity and digest, native half-open crop bounds, five validated sound parameters, rate, timing basis, phrase events or donor track/clip identity with a frozen scheduled-event snapshot, and renderer revision. Expose **Reopen print settings** and **Print new take**. Never implicitly regenerate on Open or when the donor changes. Show missing, moved or changed inputs before permitting any explicit refresh. Reprinting creates a separate verified take and one undo entry. Retain old media and the donor. Reject incompatible recipe revisions for editing without losing audio.

**Independent second decision: live scheduling.** Requires a real compiled consumer for the same voice, seek/loop/stop and note retirement, deterministic offline and live scheduling, bounded prepared PCM and graph retirement. Do not overload Forge or Strings identity. Defer this extension until the engine owner approves resource bounds and rendering semantics.

## Affected crates and tasks

Studio A/D/E/K, project storage and collection, rizz-core and rizz-persist review for recipe ownership; rizz-engine review for live scheduling only.

## Compatibility impact

Old prints load unchanged without a recipe. Explicitly decide schema versioning, unknown-field round trip and older-reader refusal before writing the first recipe. Relocation, Collect and recovery must retain both source media and final audio by identity. No new dependency proposed.

## Checks to rerun

`scripts/check.ps1`, persistence fault-injection, legacy and future readers, missing/changed donor, trim, media relocation, branch/undo, save interruption, cold reopen, repeat print, WAV comparison, master/stem delivery and genuine GUI use. Live scheduling additionally requires controlled deadline and no-allocation tests.
