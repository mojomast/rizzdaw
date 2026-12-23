# U20 (#138) · Historical CLI intent plans vs current commands

Static audit at base `6bae058e5e00c35759c3370ff4ca6301f095e856` on
`task/s1-ui01-u20-cli-intents`. Historical reference is `76ab60d00`
(`apps/rizzdaw-cli/src/agent/intent.rs` and the `intents` support modules).
Nothing from the historical implementation was imported. This packet changes
no command execution, schema, engine/DSP contract, dependency or lock file.
No build or test was run here; compilation and execution belong to the lead's
build slot.

## 1. Current entry point and measured gap

Current entry point for recipe planning:

- `apps/rizzdaw-cli/src/main.rs:156-195` dispatches dedicated commands
  (`review`, `critique`, `listen`, `workshop-report`, `new-song`, …) and then
  calls `agent::run(&argv)` at line 193 **before** `args::parse(&argv)` at
  line 196. The hand-rolled parser in `args.rs:133-161` handles only
  `render`, `render-worker`, `validate`, `info`, `scan-plugins`, help and
  version; recipe commands never pass through it.
- `apps/rizzdaw-cli/src/agent.rs:205-229` handles `blank`, `inspect`,
  `overview`, `actions`, `plan` and `apply`. `plan` calls
  `agent::batch::execute(source, recipe, None)` (`agent.rs:217`); `apply`
  calls the same function with `Some(target)` (`agent.rs:218-222`).
  `inspect` adds `revision`, `read_only` and `warnings` to the state view
  (`agent.rs:196-203`).
- `apps/rizzdaw-cli/src/agent/batch.rs:112-391` is the single plan/apply
  implementation. It parses a strict v1 recipe (`version`, optional
  `revision`, 1..=128 `actions`; `batch.rs:23-68`), loads the source bytes
  and hashes them with BLAKE3 (`load_with` at `agent.rs:94-107`), refuses
  read-only projects (`batch.rs:117-119`), refuses the non-finite warning
  (`batch.rs:120-128`), compares the optional recipe revision
  (`batch.rs:129-135`), applies and validates every action in memory, and
  publishes only when an output path is supplied. `plan` passes `None`, so
  it is non-writing; `apply` stages a snapshot and hard-links a new sibling
  (`batch.rs:474-520`), with a publish-time source hash recheck
  (`batch.rs:498-505`).

Measured gap at `6bae058e`:

- Absent historical paths: `apps/rizzdaw-cli/src/agent/intent.rs`,
  `apps/rizzdaw-cli/src/intents/` (`mod.rs`, `catalog.rs`, `motion.rs`,
  `tests.rs`) and `apps/rizzdaw-cli/tests/intents.rs`. There is also no
  `plan_intent` helper in `agent/batch.rs` and no `intents` arm in
  `agent::run`.
- Historical reference `76ab60d00` changed 10 files (+1367/-3), including
  `agent/intent.rs` (+56), `intents/mod.rs` (+272), `intents/catalog.rs`
  (+98), `intents/motion.rs` (+258), `intents/tests.rs` (+326) and
  `tests/intents.rs` (+324), plus wiring in `agent.rs`, `agent/batch.rs`,
  `main.rs` and `rack.rs`.
- Current `actions` exposes 25 recipe definitions in
  `agent/catalog.rs` (24 `action(...)`-built entries including the wrapped
  `automate` variant, plus the literal `midi_clip` entry) and 4 additional
  entries from `studio::catalog()` (`compose`, `tone`, `notes`,
  `note_edit`) = 29 action specs. Every action op emitted by the eight
  historical intents is already present (`clip`, `route`, `wobble`,
  `insert`, `rack`, `riser`), but there are **0** intent catalog entries,
  **0** phrase/parameter binders, no `intents` subcommand, no `--param`
  option and no `--revision` flag on `plan` (the pin is a recipe JSON
  field).
- Existing non-writing surface: `plan <project> <recipe|->` is the current
  read-only plan. It returns `dry_run: true`, `source_revision`, `changed`,
  `actions`, `warnings` and the projected `state`; it does not write. It
  has no phrase-to-recipe binder and no no-op signature logic.

## 2. Historical intent planner (reference behavior only)

Commit `76ab60d00` added an `intents` CLI surface:

- `intents` listed eight deterministic v1 templates: `harder-drop`
  ("make the drop hit harder"), `add-fill`, `sidechain-bass`,
  `talking-bass` ("make the bass talk"), `clear-mud` ("clear the mud"),
  `widen-chorus`, `half-time` ("half-time the drums") and `add-build`.
- `intents apply <id> <project> [--revision HASH] [--param NAME=VALUE]...`
  was a **planning** command despite the verb `apply`: it loaded the source,
  rejected a mismatched pin with `stale_revision` (exit 2), rejected
  read-only projects or any load warning, built the inspect view, bound the
  phrase to a recipe (`version: 1`, matching `revision`, generated
  `actions`), and ran the ordinary recipe planner with no publication
  destination. A satisfied template returned `changed: false`,
  `actions: 0`, `recipe: null` and no state change.
- The binder required a 64-character lowercase hex revision, matching
  `project_id`, ppq 960, no `read_only` and an empty `warnings` list. It
  checked the recipe revision again in the ordinary dry-run path and had a
  128-action ceiling. Parameter schemas had defaults and bounds (track name
  or UUID, integer ranges/choices); `--param` pairs were validated before
  binding.
- The historical tests (all not run here) covered eight planned recipes
  against a fixture without publication, satisfied-vs-refused outcomes,
  duplicate/unknown parameter refusal, catalog and revision checks, stale
  inspection, ambiguous selectors, insert de-duplication and conflicts,
  EQ solo guards, sidechain wrapper-padding handling, and build signature
  checks. A release-only test for rebinding applied prints was marked
  `#[ignore]`.

## 3. Recipe-by-recipe comparison

All eight historical binders produce actions that exist in the current
catalog, but none of the binder logic, parameter schema, no-op detection or
refusal messages exists in the current CLI.

| Intent / phrase | Historical binding and emitted action | Current equivalent at `6bae058e` and gap |
|---|---|---|
| `harder-drop` / "make the drop hit harder" | Default `Kick`, first bar 25, 16 bars, floor +2 dB (range 1..3). Scans clips in the bar span, rejects clips crossing a boundary, Forge prints, or a raise of more than 6 dB, caps at 128 actions, and emits `clip` `gain_db` only for clips below the floor. No-op if all are at or above the floor. | `clip` action accepts `gain_db` and `ClipGain` validates range/freeze. No phrase binding, bar-window clip scan, boundary/Forge guard or no-op logic. |
| `add-fill` / "add a fill before bar 33" | Default `Fill`, target bar 33 (2..last). Requires one editable clip of at most one bar, computes `start_ticks` so it ends before the target bar, and emits `clip` `start_ticks`. No-op when already placed. | `clip` action accepts `start_ticks`. No single-clip/one-bar admission or placement calculation. |
| `sidechain-bass` / "sidechain the bass to the kick" | Default `Bass` from `Kick`, depth 6 dB (1..12). Requires distinct regular tracks, checks overlap using ordinary clips or Forge score spans (ignoring wrapper padding), refuses replacing a different existing duck source, and emits `route` `duck_from` + `duck_db`. No-op when the same source already ducks at least as deep. | `route` action supports `duck_from` and `duck_db` (v2-aware in `edit/route.rs`). No overlap calculation, detector-ownership refusal or no-op. |
| `talking-bass` / "make the bass talk" | Default `Bass`, depth 60% (1..100), fixed rate pattern `1/8, 1/8T, 1/16, 1/8T`, step `1/4`, `vowel: true`. Validates enabled Forge patch or a local Auto Filter; recognizes an identical existing modulator as a no-op, refuses a different existing modulation, and refuses an existing Auto Filter on the Forge-less path. | `wobble` action exists with `pattern`, `step`, `depth`, `vowel` and optional `bars`; `edit/wobble.rs` has Forge/Auto Filter, formant-mode and dry-mix checks. No phrase binding or exact existing-modulation no-op. |
| `clear-mud` / "clear the mud" | Default `Bass`, `hz` 280 (180..450), `cut_db` -3 (-6..-1); emits `insert` of `builtin.equalizer` with band-3 bell controls. Reuses one existing enabled equalizer only when every requested control matches (no-op); refuses ambiguous/disabled slots, differing settings, automation/modulation on the slot, or active EQ solo. | `insert` action accepts `builtin.equalizer` params and `edit/device.rs` validates controls, but it **always appends** a new device. Even a repeated manually-authored recipe would stack inserts; there is no reuse/no-op or EQ-solo/automation refusal in the action. |
| `widen-chorus` / "widen the chorus" | Default `Chorus`, `width` 120 (101..140), emits `insert` of `builtin.imager` with `width` and `mono_bass_hz: 120`. Requires stereo source media on that track and applies the same existing-slot reuse/no-op/refusal checks as `clear-mud`. | `insert` action accepts `builtin.imager` params. No stereo-media requirement, existing-slot comparison or no-op. |
| `half-time` / "half-time the drums" | No parameters. Requires a saved Studio rack draft with one active full-length kick and snare pad, validates that half-time would not empty a pad bar, and emits `rack` with the transformed rack. No-op when the pad data is already unchanged. | `rack` action replaces the saved Studio drum draft from a supplied rack value (`agent/catalog.rs:266-271`). No half-time transformation or no-op binder exists; the caller must supply the full rack. |
| `add-build` / "add a build" | Default first bar 17, 8 bars (choices 4 or 8). Emits `riser` `at_bar`, `bars`, `style: "noise"`, `snare_roll: true`, `to: "drop"`. If the named `FX Rise <bar>` and `Snare Build <bar>` tracks already exist, returns a no-op only when both mute states, noise-rise ramp lanes and snare-roll clips exactly match; otherwise refuses rather than replacing. | `riser` action exists with `at_bar`, `bars`, `style`, `snare_roll`, `to`; `agent/edit/riser.rs` handles staging/materialization on apply. No existing-build signature/no-op or conflict refusal. |

Cross-cutting differences:

1. **Dry-run naming.** Historical `intents apply` never wrote; current `plan`
   is the equivalent non-writing command and current `apply` publishes a new
   file. A future port must keep any intent surface bound to `plan`
   (`output: None` semantics) and must not map it to `apply`.
2. **Revision format and order.** Historical `intent.rs` compared the pin
   before read-only/warnings and the binder required 64 lowercase hex.
   Current `batch::execute` checks `loaded.read_only` and non-finite warnings
   first (`batch.rs:117-128`) and then compares any recipe `revision` string
   (`batch.rs:129-135`). A stale pin on a newer-schema file therefore reports
   `invalid_project` (read-only) today rather than `stale_revision`. Current
   recipe parsing does not enforce 64 lowercase hex on the pin; any differing
   string fails the exact equality check.
3. **Warning policy.** Historical intents refused any load warning. Current
   `plan`/`apply` refuses only `LoadWarning::NonFiniteParam`; other warnings
   (including validation/uninterpreted/plugin-instance warnings) are
   returned in `warnings` and planning continues. `review` and `critique`
   remain stricter (any warning refuses).
4. **No-op versus action count.** Historical binders returned zero actions
   for already-satisfied phrases and rejected conflicting state. Current
   recipe execution always runs supplied actions; `changed` compares the
   resulting document/extensions to the original, while `actions` reports
   recipe length. This is why some historical no-op/refusal semantics
   cannot be recovered by simply reusing the action op (especially `insert`
   and `riser`).
5. **Invalidation model.** Historical plans bind to a byte hash and
   optional inspection snapshot. Current CLI `apply` rechecks the raw source
   hash before its hard-link publication; current CLI `plan` reads once and
   has no publication step to recheck. Rune Studio's Ideas recipes use
   snapshot pointer identity rather than a byte hash (section 4).

## 4. Read-only and stale-revision guards in current surfaces

| Surface / entry | Read-only and warning handling | Stale-revision handling | Writes? |
|---|---|---|---|
| `plan <project> <recipe|->` (`agent.rs:217` → `batch.rs:112`) | Refuses `read_only` with `invalid_project` and `READ_ONLY_BANNER` (`batch.rs:117-119`); refuses `NonFiniteParam` (`120-128`); other warnings pass through. | Compares optional recipe `revision` against BLAKE3 of loaded bytes (`129-135`), returning `stale_revision` exit 2. | No. |
| `apply <project> <recipe|-> <new>` (`agent.rs:218-222` → same `execute`) | Same checks before any action. | Same initial pin check plus publish-time raw-source hash recheck before hard link (`batch.rs:498-505`), returning `stale_revision`. | Yes, only a new sibling `.rizz`/`.rizz.json`; never overwrites (`output_exists`). |
| `inspect` / `overview` (`agent.rs:196-203, 214-215`) | `inspect` reports `read_only: true` and `warnings`; no refusal. `overview` is derived from `inspect`. | Reports the BLAKE3 `revision` of the loaded bytes; no pin is accepted. | No. |
| `project.rs` (`validate`/`info`/`render`, `load_project`/`open_project`) | `load_project` opens with the shared `LiveMidiCodec`; `validate` and `info` print load warnings. `render_command` does not reject a read-only source because it writes a new WAV, not the project; `render` requires no project publication. | No revision pin on these commands; `render` reads the source once and writes only its output WAV. | `validate`/`info` no; `render` writes a new WAV, never the project. |
| `review <project> --revision HASH …` (`review/mod.rs`) | `linear_document` refuses `loaded.read_only` or any warnings with `unsupported_project` (`review/mod.rs:128-148`); `--revision` must parse as hex (`41-69`) and raw bytes must hash equal (`83-89`). | `stale_revision` before decode and again after render; media snapshot is checked too (`review/mod.rs:91-124`). | No project/media writes; JSON on stdout only. |
| `workshop-report <project> --revision HASH …` (`review/workshop.rs`) | Reuses `linear_document` (`workshop.rs:195-196`), so read-only/warnings silently refuse with exit 2. | Pinned revision checked against bytes (`149-154`) and project re-read/rechecked before returning (`216-217`). | No; private silent adapter, stdout bounded envelope only. |
| `listen <project\|wav>` (`review/listen.rs`) | Project path uses the same `linear_document`, refusing read-only/warnings with `unsupported_project` (`review/listen.rs:77`). | No `--revision` pin; raw project hash is rechecked after render (`192-195`). | No. |
| `critique <project> --style …` (`critique.rs`) | `decode_project` refuses `read_only` or any warnings (`critique.rs:89-96`); errors print on stderr and return exit 4 (`critique.rs:40-46`). | Reads bytes before and after measurement and refuses if the file changed (`critique.rs:144-155`); no `--revision` pin. | No; advice/fix recipes are output only. |
| Rune Studio Ideas (`controller/ideas.rs`, `studio/ideas.rs`, `studio/commands.rs:291-295`, shared `apps/rizzdaw/src/coach/{plan,load}.rs`) | `preview_idea`/`load_idea` rebuild plans in memory; `apply_idea` refuses `extensions.newer_schema.is_some()` with "Newer project is read-only" (`controller/ideas.rs:130-133`), frozen/locked tracks, pending gestures/plugins. `load` accepts only strict 1-action v1 Automate/Route JSON up to 4 KiB and rebuilds the exact JSON before applying (`coach/load.rs:12-45, 71-131`). | `Preview` is pinned to a `Weak<Document>` pointer plus `TrackId` (`controller/ideas.rs:19-28`); any project replacement/edit or track change makes `matches` false ("Project or track changed · preview again", `120-125`). The UI dialog/Apply also pin document pointer, selected track and a local revision counter (`studio/ideas.rs:40-61, 376-388`). No byte-hash revision exists on this surface. | `save_recipe` writes a new sibling `.json` via temp file + hard link, never overwrites (`controller/ideas.rs:65-85`); `apply_idea` is one undoable in-memory edit after confirmation. |

Existing refusal coverage found during inspection (not modified):

- `apps/rizzdaw-cli/tests/agent.rs::stale_bounded_and_malformed_requests_fail_closed`
  exercises stale `apply` and read-only `apply` (via `schema_version: 999`)
  but does not assert `plan` refusal, matching revision on the read-only
  file, or unchanged source bytes/directory contents.
- `apps/rizzdaw-cli/tests/clip_gain.rs::frozen_sibling_and_read_only_project_refuse_even_a_no_op`
  exercises read-only refusal through `apply`.
- `apps/rizzdaw-cli/tests/review.rs::stale_duplicate_bad_options_cancel_and_media_substitution`
  checks stale revision at the review CLI boundary; `src/review/tests.rs::cancellation_in_preroll_and_late_replacements_publish_nothing`
  checks stale replacement during execution.
- `apps/rizzdaw-cli/tests/workshop_report.rs` covers stale/revision option
  refusal for the private adapter.
- `experimental/rune/src/controller/ideas.rs` tests snapshot/selection
  invalidation (`changed_selection_snapshot_and_failed_swap_cannot_apply`)
  and recipe round-trip; `apps/rizzdaw/src/coach/tests.rs` has the Classic
  stale guard test. No read-only newer-schema test was found for the Rune
  Ideas page in this inspection.

## 5. Tests added in this packet (written, not run)

Both tests are isolated to existing test modules/fixtures and do not alter
runtime code:

1. `apps/rizzdaw-cli/tests/agent.rs::plan_and_apply_refuse_stale_revision_and_read_only_without_writing`
   - Uses the existing `Session` JSON fixture.
   - First proves that a matching recipe revision still plans (`dry_run`,
     `source_revision`, one directory entry) as a control.
   - Asserts both `plan` and `apply` return `stale_revision` for a stale pin,
     leave the source bytes unchanged and create no output.
   - Copies the fixture to `newer.rizz.json` with `schema_version: 999`,
     pins the matching BLAKE3 revision, verifies `inspect` reports
     `read_only: true` and that revision, then asserts both `plan` and
     `apply` return `invalid_project` with `READ_ONLY_BANNER`, leave the
     source and newer file byte-identical and add no directory entries.
2. `apps/rizzdaw-cli/src/review/tests.rs::newer_schema_is_refused_read_only_before_selection_or_media`
   - Builds a newer-schema (`schema_version: 999`) JSON variant of the
     existing `Fixture` document with the real `BuiltinParamCodec`.
   - Pins its exact BLAKE3 revision in `Request`.
   - Asserts `Request::execute` returns `Error("unsupported_project")` before
     selection/media work, leaves the file unchanged and creates no new
     files in the fixture directory.

Not added (kept as explicit follow-ups): a CLI `intents` implementation or
binder, a new read-only planning command, a Rune Studio/Classic recipe test
for newer-schema Ideas preview/apply, a warning-policy test for `plan`
(non-finite vs other warnings), and tests for `critique` read-only refusal.

## 6. Boundaries, decisions and blockers

- **No new read-only planning surface implemented.** The current `plan`
  (`batch::execute(..., None)`) is already strictly non-executing and is the
  natural host for a future intent binder: a binder should only produce a
  revision-pinned v1 recipe and delegate to the existing plan path, never to
  publication. Because this packet is planning-only and forbids command
  execution changes, that binder is intentionally not added.
- **Port prerequisites.** Before porting any historical intent, decide:
  whether the CLI should expose phrase templates or only a documented plan
  schema; whether to require an inspection snapshot/`--revision` on the
  intent surface; whether to tighten current warning refusal to match
  historical intents; and how to preserve historical no-op/conflict refusal
  for stateful actions such as `insert` and `riser` without changing action
  execution semantics. The eight action ops already exist, so the work is
  binder/schema/idempotence logic, not new DSP or engine capability.
- **Verification blocker.** This worker cannot compile or run tests. The two
  new tests and formatting checks must be executed on the lead's build slot.
  Static inspection found no type/import ambiguity in the added lines, but
  that is not a substitute for a run.
