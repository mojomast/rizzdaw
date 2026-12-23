# RizzDAW 0.9.3 S1 — independent workflow review, 2026-12-23

**Question:** How can we shorten the time from contributor handoff to a verified Studio build musicians can use, with the same resources and confidence? Please review read-only. Return recommendations to Kyle; do not start jobs, contact contributors or change the board.

## What we are delivering

We are combining parallel work on Studio composition, instruments, mixing, project safety and audio into one candidate. Success means a musician can create, edit, save, relocate, reopen and export a real project. Preserve one document, engine and undo history, canonical DSP and automation, editable recipes and independently playable prints.

| Milestone | Observed result | Decision |
|---|---|---|
| [CP4d musician evaluation](https://github.com/mojomast/rizzdaw/issues/37#issuecomment-8008203149), `1951cd6227ae` | Core 90/100, professional workspace 82.5/100; target ≥90 each. Startup without demo media, path selection and backup clutter hinder daily use. | Baseline only; listening unassessed. |
| Gate 4j → 4k → 4k1 | 4j passed 606/607 selected tests. 4k failed to compile after combining changes. 4k1 compiled after a viewport correction. | Different test selections; do not compare pass rates as product scores. |
| [4k1 replay](https://github.com/mojomast/rizzdaw/issues/186#issuecomment-8011272591), `6b7f6a8a416fc9969402574482e260c138032796` | 276 unique selections: 270 passed, 3 failed, 3 ignored. RE2 reused protected executables across two non-overlapping packets. | Held. Repeated test failures are not yet confirmed user-facing defects. |

This documentation branch is not the replay candidate. Main remains at `0baab77ecffe`. The [board](https://github.com/users/mojomast/projects/1) is authoritative for current assignments; this is a snapshot. At the last reconciliation 50 of 202 cards were in Review, 16 in Verification and one Ready to Integrate. Cards include ideas and historical work; counts are not a completion percentage.

## How work moves

1. **Dispatch.** Astra coordinates one shared queue. Owners receive an exact base, bounded paths, dependencies, expected result and checks. Refill to 8–12 actionable assignments when three remain. Branches and worktrees isolate contributors. A packet may cover several cards or many tests.
2. **Intake.** Check parentage, changed paths, conflicts and lockfiles before spending build time. VERIFY01 compares claims with the [evidence queue](s1-verification-queue.md); Astra cross-checks live candidate SHAs because the reviewer lacks Project access. The first 25 reviews led to a 32-card reconciliation with 19 status changes. Reviews themselves execute no tests.
3. **Replay.** One heavy build per machine, locked offline inputs and storage guards. Record exact commit, tree, executable identity, features, platform, selected names and outcomes. Reuse matching binaries. Separate author checks, independent execution, ordinary GUI journeys, listening and musician acceptance. Changed heads require an impact review and affected rechecks.
4. **Track.** Status describes workflow; Implementation describes maturity; Verification records evidence; Dispatch signals attention. Next action and evidence links the handoff. Preserve owners, human edits and historical results. Return defects to owners; explicitly defer proposals outside scope.
5. **Coordinate.** One five-minute monitor collects changes. A private journal tracks event cutoffs and dispositions. Routine coordination intervals: urgent 5 minutes, builds 15, active 30, quiet 60. Reconcile fully every two hours; summarize every four, escalating blockers and milestones sooner. Mechanical checks are scripted. Activation counts do not measure token spend.

## What happens next

| Path | Owner and exit condition |
|---|---|
| Unblock the build | PRODUCER diagnoses group Shift-resize after undo/redo (#145). Astra tracks keyboard recovery stack overflow and Collect path-focus mismatch (#186). Preserve assertions, distinguish fixture errors from product bugs, replay all three and affected suites. Account separately for ignored probes. |
| Qualify the successor | Astra combines compatible fixes. RE1 verifies clean standalone startup, ordinary save/reopen, relocation and export (#35). Windows #36 is separately supervised on CP4d; results cannot transfer automatically. Baba receives the admitted successor without coaching (#37). |
| [Manifold](https://github.com/mojomast/rizzdaw/issues/14#issuecomment-8011639882) | Lucas was asked to order 43 open upstream PRs by dependency and identify superseded work. Upstream merge and Studio pin adoption are separate decisions. |
| [Plugin inspector](https://github.com/mojomast/rizzdaw/pull/16#issuecomment-8011640365) | AWK reports 37 mock-host passes. Independent preview replay → Astra Studio adapter #30 → RE2 fixtures #29/#30 for acknowledgement, cancellation, rollback and newer editor writes. |
| [Landing](https://github.com/mojomast/rizzdaw/issues/206#issuecomment-8011639162) | Astra reconciles conflicting scope counts across nine cumulative review boundaries, records inclusions and deferrals, verifies #205 checks and rehearses rollback. Kyle approves scope and exact final fast-forward separately from release. |

## Requested review output

Identify the critical path to the **next musician-ready candidate** separately from final landing. Which parallel lanes can safely wait? Examine packet size versus review capacity, stale candidate rework, repeated board transcription, idle monitoring, build contention and late conflict discovery. Use the [dashboard](s1-dashboard.md), [register](s1-register.md) and [consolidation plan](https://github.com/mojomast/rizzdaw/blob/725fb7a8acc79fe3c4c7d00ad63d89543e03adff/docs/rune/s1-consolidation.md) as historical context; dated receipts above supersede older results.

Return three ranked changes. For each give observed evidence versus hypothesis, owner, effort, expected benefit, risk, a reversible one-week experiment and a stop condition. Suggest what to stop doing. Where data is missing, specify the smallest measurement needed rather than inventing savings. Useful measures: median handoff-to-independent-result time, age of oldest actionable review, rebuilds per accepted change, repeated checks due to stale SHAs, and regressions escaping into ordinary use.

Keep the existing resources, one coordinator, independent checks, pinned dependencies, user originals and evidence. No extra paid capacity, device access, private artifacts, weaker tests or bypassing approval gates. If links are inaccessible, use this snapshot and list uncertainties.
