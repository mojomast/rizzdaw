# AUDIT01 final summary (SPEC §10.5 handoff)

TASK: AUDIT01 parallel audit — STATUS: **partial-complete** (all 134 IDs dispositioned; independent review and runtime evidence remain incomplete where marked).

## Baseline and artifacts
- Baseline commit `cb206c55f8e16af82db4da46c08d623d5139cf1c`; tree `7ffa88c98213a1f3714486fe2dd779de7dfb98a5`; parent `6bae058e5e00c35759c3370ff4ca6301f095e856`; clean tracked state; history not shallow; 3,204 tracked files; 592 refs; 6,615 commits reachable.
- Plan branch `origin/task/s1-audit-plan` `fedfcdcbf40df8ff1720a607206e69072d23238e` (docs-only children of baseline). Integration tip observed equal to baseline at setup. Newer contributor branches recorded separately in `coverage.tsv` / `missing-integration.md`.
- Results branch `task/s1-audit01-results`: `docs/rune/audit01/{coverage.tsv,baseline.md,capabilities.md,missing-integration.md,musician-friction.md,integrity.md,opportunities.md,summary.md}`. Private logs/protected executables in `audit-private/` (not on results branch).
- Lock SHA-256: root `3b07e723292a175ad666206c556fc82b34b1dca9690ed2787050a72a703a35cb`; Rune `b0c654d61f0bea29001dd3d168298299ab7e828f9b67662b6270e71c5abde916`.
- Host: Windows, Rust/Cargo 1.100.1. `gh` token lacks `read:project`; Project 1 unavailable; issues were read-only via `gh`.

## Totals reconciled to 134 unique IDs

| Wave | Confirmed | Partial | Hypothesis | Working alternative | Deliberate gate | Total |
|---|---:|---:|---:|---:|---:|---:|
| 1 (BC/TV/DSP/HR) | 17 | 21 | 0 | 1 | 1 | 40 |
| 2 (AT/PS/WC) | 14 | 18 | 0 | 2 | 0 | 34 |
| 3 (MF/PG/PF) | 15 | 15 | 2 | 0 | 0 | 32 |
| 4 (AR/RR/CO) | 7 | 9 | 12 | 0 | 0 | 28 |
| **Total** | **53** | **63** | **14** | **3** | **1** | **134** |

- `queued` count = 0. Every ID has a status and one evidence row in `coverage.tsv` (all 134 unique IDs; 40+34+32+28=134).
- Evidence levels are recorded per row. Most are **source review only**; selected rows include compiled/executed protected-binary tests. Ordinary GUI, listening, physical-device and cold-process evidence limits remain explicit per row.
- Independent challenge reviews completed for **AT03/AT09, BC05/AT04, BC06, PS06, HR05, AT08, WC09** (reviewer returns: agree with corrections for AT03/AT09, BC05/AT04, BC06, HR05; agree for PS06; agree on AT08 rate guard but **refuted** resampler hang; **disagreed/refuted** WC09 zero-prefix defect). Other rows marked `reviewer=lead-executed-baseline` are lead test runs, not independent reviews.

## Commands actually run (summary; logs in private `audit-private/logs/`)
- Git verification: `git rev-parse HEAD/HEAD^{tree}/HEAD^@`, `git status --porcelain`, `git rev-list --all --count`, `git for-each-ref`, `git ls-files`, `Get-FileHash Cargo.lock experimental/rune/Cargo.lock`.
- Rune Studio/lib test no-run (locked/offline, `workspace-experimental,manifold-experimental`, private target): `cargo test ... --bin studio --lib --no-run --message-format=json` → exit 0, 5m33s. Protected copies: lib exe 46,104,576 B SHA-256 `f769896741f42e7455f37a03d2f15cfa9c965453249bbee3784d2a13d96fb45f`; Studio exe 119,781,888 B SHA-256 `1bc91d999df9f61e4f7f03b4c6064f53119b328510fc9e4ace3f8dc9b4f54992`. `--list` counts: lib 513 tests / 24 ignored; Studio 1,153 / 9 ignored.
- Engine tests no-run (locked/offline `-p rizz-engine --tests`): exit 0, 2m31s; 36 protected executables. Exact engine tests run by lead/workers include `routing_sends` 3/3, `j7_routing` 5/5, `clocked_effects` 9/9, `effect_lanes` 4/4, plus AT03/AT05/AT07/AT11/AT06/TV/BC/WC exact tests listed in each coverage row.
- Rune lib exact runs (all 1 passed/0 failed): stretch pitch, Forge refuse/backing, automation pass/reopen, save probe, sidechain 3 tests, relink, wrong-media, save external media, record/recovery etc., as listed in `coverage.tsv`.
- 16 rows carry executed/lead or independent review notes; exact names/logs are in `coverage.tsv` and `audit-private/logs/`.
- Rebuildable cargo `target` caches (~8.2 GB) were discarded after C: reached zero free space during documentation; protected executables, hashes, logs and evidence were preserved.

## Missing / NOT RUN
- No ordinary Rune Studio GUI launches, physical audio/MIDI/display tests, listening tests, real hardware/plugin fixtures, real ENOSPC/kill/two-pin filesystem runs, or Windows 150% DPI/multi-monitor runs were executed.
- No full test suite, no feature-split `--list` builds, no new product code or CRs, no Project 1/board edits, no public posts, no paid resources.
- Most findings are static source review; runtime reproductions remain pending as stated per row. Independent reviewer feedback was applied; several medium findings still lack a separate reviewer.
- 0.9.3 packaging/release artifact does not exist; v0 migration scope is synthetic history; upstream `fbc6b853d` unavailable locally.

## Top ten actions ranked by impact × reproducibility
1. **Fix modal input isolation** — Welcome/recovery fallback shortcuts dispatch behind the modal (`BC09`, `studio.rs:1525-1546,1583-1595,1645`) and Export path prompt leaks Space/global shortcuts when a button is focused (`MF08`, `output.rs:302-320,833-866`). Source-reproducible and high impact on quit/save/undo isolation.
2. **Make recovery discoverable and deterministic** — corrupt original suppresses valid checkpoints (`PS06` reviewed, `recovery.rs:270`); interrupted staged generations aren’t offered (`PS01`); Recover→Ctrl+S default name is the raw hidden checkpoint filename and fails destination validation (`MF10`, `session.rs:650-667,869`); uncommitted takes never checkpointed.
3. **Reset all transport-discontinuity state** — Seek/Stop skips non-keyed Builtin/Clocked and Plugin/Instrument state (`AT03` high, `AT09` reviewed, `engine.rs:962-993`, `plan.rs:206-214`); pre-seek impulse/tails can sound at new position. Reviewer agreed; contributor `ba930ffc` is partial and unmerged.
4. **Extend tempo-map provenance to delayed lanes** — non-clocked builtin/plugin/track-channel/Forge automation uses new tempo table for in-flight samples (`BC05`/`AT04` reviewed; ~10 dB error in concrete 120→60 swap). Contributor fixes cover builtins/plugins only; track/Forge remain open.
5. **Stop silently substituting missing instruments** — missing CLAP instrument MIDI clips play generic Synth fallback while warnings are hidden (`PS07`, `plan.rs:1797-1801,1947,1639-1657`; Studio never reads `ctl.warnings()`); Forge open-time print key not verified and warnings dropped (`HR01`).
6. **Fix explicit preset replacement and macro ownership** — draft replacement keeps stale manual macro deviation and can silence Osc level (`BC06` reviewed, `WC02`; `controller/forge.rs:374-398,647-674,744-754`); CLI replacement ignores rack macros; bypassed rack stale; direct path refuses presets draft accepts.
7. **Unify controller edit validation/undo routes** — individual `edit()` bypasses locked/read-only/gesture/plugin-pending gates, `set_mix_duck` accepts NaN/out-of-range (`AR05`); rate change blocked after any history (`AT08` guard confirmed); recover/audio fault paths differ classic vs Rune (`AR06`).
8. **Make export truth consistent and nonblocking** — Float32 master is hard-clipped yet report suppresses clip flag and docs claim finite overs preserved (`BC12`); stems exclude buses/returns/master so don’t sum to Master (`AT02`); CLAP Mix export runs synchronously on UI thread and blocks stems/cancel (`MF09`).
9. **Harden save retry/backup and failure surfacing** — failed SaveFlight drops SaveTarget (next Ctrl+S becomes Save As), Windows retry creates another full backup per failure, two Windows pins block rename, cleanup errors hidden (`BC08`, `PS01/PS02/PS08`); paths tested by targeted lib probes but not real fault boundaries.
10. **Harden test validity and gates** — weak stretch/device audio oracles accept silence/arbitrary finite PCM (`TV06`/`TV10`); in-memory “reopen” tests (`TV08`); duplicate gate runs/zero-test default targets (`TV01`/`TV02`/`TV09`); add the specific regressions named in coverage before crediting green results.

## SPEC §10.5 handoff format
- REQUIREMENTS COMPLETED: 134/134 AUDIT01 assignments dispositioned; 53 confirmed, 63 partial, 14 hypothesis, 3 working alternative, 1 deliberate gate. No product requirements implemented (audit-only restrictions).
- ARTIFACTS: `results/docs/rune/audit01/*` on `task/s1-audit01-results`; private `audit-private/{logs,protected,notes,queue.tsv,update_row.py}`.
- CHECKS RUN: see above and `coverage.tsv` per-ID evidence; protected builds/gates passed; no full workspace/Studio GUI gates.
- NOT RUN / BLOCKED: GUI/listening/hardware/platform-release checks listed above.
- CONTRACT CHANGE REQUESTS: none drafted; candidates identified in `opportunities.md` (detector telemetry, sampler instrument, persisted snapshots/morph rules/arrangement transactions, CR for new core contracts).
- DEPENDENCIES REQUESTED: none added; existing Rune/Manifold git pins unchanged.
- OPEN FINDINGS / RISKS: see `integrity.md`, `missing-integration.md`, `musician-friction.md`, `coverage.tsv`.
- CLEAN-ROOM ATTESTATION: "I did not access forbidden sources (§0.2)." All findings derive from repo, spec, public docs/standards and general audio knowledge.
- NEXT READY TASK: route reviewed actionable findings to Astra/owners; commission independent runtime reproductions and CRs as listed in `opportunities.md` order.

## Exact resume instructions
1. Checkout `task/s1-audit01-results` worktree (`results/`); verify baseline `cb206c55f8e16af82db4da46c08d623d5139cf1c` clean in `baseline/`.
2. Read `docs/rune/audit01/coverage.tsv`, `summary.md`, `integrity.md`, `musician-friction.md`, `opportunities.md`.
3. For outstanding runtime validation, build a matching locked/offline Studio/lib/engine test target in a **private target dir with adequate disk (>10 GB)** and run only exact discovered names (`--list` positive match, `--exact --test-threads=1`); prioritize the top-ten rows above and the “next_action” field of each coverage row.
4. Keep agents capped as requested; never exceed the current host concurrency instruction. Do not post or edit board cards; send reviewed increments to Astra through the authorized route.
