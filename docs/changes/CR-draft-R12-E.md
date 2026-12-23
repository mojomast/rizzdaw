# R12-E · Exclusive publication of named directories

**Status:** Draft, 2026-12-23. Kyle/platform-owner decision pending.

## Reason

E2 requires a musician-selected final stem directory; E4 requires safely establishing an owned checkpoint directory. Both must preserve existing destinations even during a race. See the [execution board](../rune/wsp2-r12-board.md).

## Old behaviour

The stem stage is verified and flushed, then a late unique destination is chosen. An existence check followed by `std::fs::rename` is insufficient to protect a racing empty directory. Creating the destination first and linking members one at a time exposes partial sets. The proposed deterministic name was withdrawn.

## New behaviour

Approve design of a small integrator-owned, safe platform adapter: publish one verified, already populated directory as a single new child of a pinned parent. Fail on any existing entry, changed stage or parent identity, redirection, missing primitive or unsupported filesystem. Return a distinct committed outcome so callers cannot report cancellation after success. No check-then-replace fallback. Evaluate directory-relative Linux `RENAME_NOREPLACE`, macOS exclusive rename and Windows handle-relative rename with replacement disabled. Require independent platform review before adoption.

## Affected crates and tasks

Rune E2, E4, K, platform integration and Windows verification. Keep platform details outside Studio. Dependency, unsafe boundary and workspace membership decisions require separate explicit approval.

## Compatibility impact

No document, audio or public core schema impact. Keep machine workflows stable. Unsupported environments retain late unique stem names and existing verified sibling recovery publication.

## Checks to rerun

`scripts/check.ps1`, fault-injection, existing delivery and recovery tests, two concurrent publishers, late empty/populated directory, files, symlinks and junctions, swapped parent and stage, unauthorized marker, volume mismatch, cancellation before commit and interruption after commit. Verify original and foreign bytes, no partial output and no false success on every supported platform.
