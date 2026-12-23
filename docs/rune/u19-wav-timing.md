# U19 · WAV timing review (issue #189)

Review base: `6bae058e5e00c35759c3370ff4ca6301f095e856` on
`task/s1-ui01-u19-wav-timing`. Initial scope was read-only WAV timing review
using the existing engine comparator and generated files only (no input
capture, recording-device access, engine/DSP/audio contract change or offset
application). Follow-up `CR-draft-U19.md` authorizes the additive future-take
offset contract and explicit timing-review Apply path described below; no
engine/DSP/audio contract changed then or now.

## Existing entry points and gap (before this change)

- Engine: `crates/rizz-engine/src/alignment.rs:73` `align_wavs` (two WAV paths,
  48 kHz etc., first two seconds, mono/stereo) and `:84` `align_mono` (worker
  memory path). Both call `:300 measure`, returning signed `lag_frames`,
  `lag_ms` (late positive), `correction_ms` (negated lag), `confidence`, and
  `inverted` polarity. File access, allocation and analysis belong on a worker
  (`:1-2`, `:82-83`). Existing engine tests cover direct Pearson equivalence,
  one-frame maximum-window resolution, inverted noisy echo, zero/both limits,
  weak/ambiguous refusal.
- CLI: `apps/rizzdaw-cli/src/alignment.rs:17` calls `align_wavs` and emits JSON
  (`lag_frames`, `sample_rate`, `lag_ms`, `correction_ms`, `confidence`,
  `inverted`) or structured errors. `apps/rizzdaw-cli/tests/alignment.rs`
  already tests 48 kHz stereo PCM versus inverted mono float at +600 frames
  (+12.5 ms late, -12.5 ms correction, reverse -600 frames) without writing
  either file, plus malformed/refusal cases.
- Classic reference only: `apps/rizzdaw/src/capture/timing.rs:163` “Measure
  delay”, `:259` “Use correction” replaces the manual offset only after an
  explicit click; `correction_ms()` is rounded to whole ms and clamped to
  ±1000 ms (`:254`). Existing takes stay put; the offset applies to future
  takes after the user saves input preferences separately. Punch takes force
  the progress offset to 0 (`apps/rizzdaw/src/capture/progress.rs:58-62`).
- Rune Studio gap: Record (`experimental/rune/src/studio/record.rs`,
  `record/header.rs`) has no WAV timing comparison and no offset control.
  `controller::record::Settings` has no `offset_ms` field;
  `controller/record/native.rs:35` includes `offset_ms` in the shared worker's
  `Preferences` but always leaves it at the default 0. `docs/rune/desktop-parity.md`
  still records “Set offset manually, compare WAV timing” as unchecked.

## Read-only review path added

- `experimental/rune/src/controller/timing.rs` (`rizzdaw_rune::controller::timing`):
  `Report::measure(reference, recorded)` calls the existing `align_wavs` and
  maps its error to text. `Report` formats direction/confidence/polarity,
  exact frames/rate, and a proposed whole-ms future-take offset
  (`round()` then clamp ±1000 ms). Measuring never writes either WAV, changes
  settings or applies an offset; the explicit Apply contract added later is
  described below.
- `experimental/rune/src/studio/record/timing.rs`: Record-page section mounted
  below the MIDI section. Two WAV pickers (`tx.open_file`), “Measure delay”
  running `Report::measure` on a worker thread (`rune-timing-review`), and a
  report surface showing `timing-status`, `timing-detail` and
  `timing-apply-note`. The worker is joined from `record::timing_poll`, wired
  into `Studio::poll`; no input or device is opened. After a fresh valid report
  an explicit Apply control is offered; nothing is applied until it is clicked
  (see “Future-take capture offset and explicit Apply” below).
- `experimental/rune/src/studio/record.rs` mounts the section on Record
  (stacked below MIDI in compact layout); `record/header.rs` raises the scroll
  panel height to fit it. `bin/studio.rs` calls `record::timing_poll` each
  poll.

## Generated-fixture evidence design

All fixtures are generated in temporary staging folders; no captured audio or
device is used. Values are specified from timing arithmetic, not derived from
the implementation:

| Fixture | Reference cue | Recorded cue | Expected report |
|---|---|---|---|
| Controller + Studio: inverted late | 48 kHz mono float32, 8192 frames, +0.25 at frame 1000 | -0.25 at frame 1600 | lag +600 frames, 12.5 ms late, correction -12.5 ms, proposed -13 ms, inverted true, confidence > 0.9999, both files byte-identical after |
| Same pair reversed | negative impulse at 1600 as reference | positive impulse at 1000 as recorded | lag -600 frames, 12.5 ms early, correction +12.5 ms, proposed +13 ms, inverted true |
| Controller: same polarity early | 48 kHz mono float32, 8192 frames, +0.3 at frame 1000 | +0.3 at frame 520 | lag -480 frames, -10.0 ms early, correction +10.0 ms, proposed +10 ms, inverted false, confidence > 0.9999 |
| CLI: same polarity early | 48 kHz mono float32, 4096 frames, +0.4 at frame 1000 | +0.4 at frame 760 | JSON `lag_frames` -240, `lag_ms` -5.0, `correction_ms` 5.0, `inverted` false, confidence > 0.9999, files unchanged |
| Refusal | 48 kHz fixture | 44.1 kHz fixture (or missing selection / mismatched rates) | error text reports the rate mismatch; no report/revision change; both files unchanged |

The mounted Studio test also clicks both pickers (`rt.resolve_file_dialog`),
clicks `timing-measure`, waits for the worker, asserts `timing-status`,
`timing-detail`, `timing-apply-note` text and the presence of `timing-apply`
without clicking it, and asserts the offset remains 0, no preference file is
written, the document `Arc` is pointer-identical, revision and dirty state are
unchanged, and both WAV byte vectors are unchanged. It targets the estimated
timing worker with a bounded 10 s test deadline; physical capture is not
involved.

## Future-take capture offset and explicit Apply (CR-draft-U19)

`docs/changes/CR-draft-U19.md` carries the contract draft for the additive
`Settings.offset_ms` / `Report::apply_with` change and its persistence and
refusal semantics. Implemented on this branch (not merged; integrator/RE2-Astra
approval pending):

- `controller::record::MAX_OFFSET_MS = 1000`;
  `Settings { offset_ms: i32 }` default 0; `Settings::validate_offset` enforces
  ±1000 ms in `Settings::plan` before the worker opens; `record/native.rs`
  forwards `settings.offset_ms` into the shared worker `Preferences.offset_ms`.
  The shared desktop worker itself is unchanged and keeps its existing
  punch/count-in/pre-project-zero rules. No engine/DSP/audio contract changes.
- `controller::timing`: `SourceStamp` stores each reviewed WAV's path, byte
  length and BLAKE3 digest; `Report` carries both stamps (`Clone`, no longer
  `Copy`); `Report::measure` hashes before and re-verifies after alignment;
  `Report::verify_sources` refuses missing/empty/changed files;
  `Report::apply_with(settings, persist)` verifies sources, validates ±1000 ms,
  invokes `persist(replacement)` before any mutation, then replaces
  `settings.offset_ms` (never adds) and returns `Applied { previous_ms,
  offset_ms }`. Measuring and review alone never write files, preferences,
  settings, document or history. Apply touches only future-take settings and
  the separate preference, so it creates no undo/redo entry and leaves
  undo/redo history and document/audio state unchanged.
- `studio/record/offset.rs` persists the whole-ms preference atomically to
  `<paths.local>/recording-offset.txt` (create-new temp, `sync_all`, rename),
  separate from `.rizz` project saves; load clamps ±1000 ms and defaults
  malformed/missing to 0. `Studio::new` restores it outside tests; tests call
  `record::restore_offset` with an isolated profile directory.
- `studio/record/timing.rs`: after a successful report, `timing-apply`
  (“Apply {offset:+} ms”) is shown only while the measure-start `Guard`
  (session id, document revision, device/channel/stereo route) and selected
  WAV paths still match. Stale context keeps the report visible, hides Apply
  and shows “Review stale: … Measure again; nothing applied.” Clicking Apply
  re-verifies source stamps and persists before mutating settings; success
  clears the report and shows `timing-applied` plus footer notice, while any
  stale/missing/changed/persist refusal leaves settings, profile, project,
  history and WAVs unchanged and shows `Timing offset not applied: …`.
  Choosing either file or starting a measure clears Apply state; there is no
  auto-apply.
- The earlier “receipt for RE2/Astra” items remain required for independent
  replay: issue #189, owner UI01-ALIGN, base/head/tree/parents, touched paths,
  feature/build command and artifact identity, fixture WAV SHA-256 digests
  with expected vs measured lag/polarity, existing project bytes/PCM/take IDs
  before and after, applied-offset before/after (replacement not addition),
  stale/missing/mismatched refusal results, and remaining limitations (no
  physical loopback/device qualification here). Issue/head metadata and
  SHA-256 fixture digests are assembled by the lead's build/replay slot; they
  were not generated here because no cargo/build/test was run.

## Tests written (not run in this environment)

Compilation, cargo test and clippy were not run here (no build slot; no
cargo build/test/clippy). Lightweight checks only: `rustfmt` on changed files
and `git diff --check`.

- `experimental/rune/src/controller/timing.rs`:
  - `generated_wavs_report_known_lag_inverted_polarity_and_do_not_write`
  - `generated_same_polarity_early_cue_reports_negative_lag_and_positive_offset`
  - `mismatched_rates_are_refused_without_a_report_or_file_change`
  - `proposed_offset_rounds_and_clamps_to_classic_bounds`
  - `apply_replaces_offset_never_adds_and_leaves_files_unchanged`
  - `apply_refuses_stale_source_and_persist_failure_without_mutation`
  - `apply_refuses_a_deleted_source_without_mutation`
- `experimental/rune/src/controller/record.rs`:
  - `bounded_plans_obey_worker_limits` (offset default and ±1000 ms bounds)
  - `invalid_settings_cannot_reach_worker_or_consume_arm` (offset validation)
- `experimental/rune/src/studio/record/offset.rs`:
  - `offset_preference_round_trips_clamps_and_refuses_invalid_writes`
- `experimental/rune/src/studio/record/timing.rs`:
  - `mounted_record_page_reviews_known_lag_and_polarity_without_side_effects`
    (no-apply read-only path, now verifies Apply is offered but not taken)
  - `apply_replaces_offset_persists_and_preserves_document_and_files`
    (replacement + save/reopen + preference restore)
  - `undo_redo_do_not_change_the_applied_offset`
  - `stale_source_change_is_refused_without_partial_writes`
  - `stale_context_hides_apply_and_refuses_without_mutation`
  - `apply_persistence_failure_leaves_offset_and_project_unchanged`
  - `compact_timing_controls_and_names_stay_inside_panel_bounds`
  - `mounted_mismatched_rate_shows_error_without_side_effects`
  - `missing_file_and_mismatched_rate_are_refused_without_a_report`
- `apps/rizzdaw-cli/tests/alignment.rs`:
  - `early_same_polarity_pair_reports_positive_offset_without_inverting`

Suggested commands for the lead/build slot (not executed here):

```text
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::timing::tests:: -- --test-threads=1
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::record::tests:: -- --test-threads=1
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio record::timing::tests:: -- --test-threads=1
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio record::offset::tests:: -- --test-threads=1
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio record::header::tests:: -- --test-threads=1
cargo test --locked -p rizzdaw-cli --test alignment
cargo check --locked --manifest-path experimental/rune/Cargo.toml --all-targets --features workspace-experimental,manifold-experimental
cargo check --locked --manifest-path experimental/rune/Cargo.toml --bin studio
```

## Boundaries and blockers

- Initial review added no input capture, device enumeration/opening, loopback
  probe, file mutation, history edit or offset application; the follow-up adds
  only explicit future-take offset apply as described above. No existing take,
  media file, WAV file, document edit or audio/engine state is written by
  review or Apply.
- Offset application is implemented on the U19 branch behind
  `docs/changes/CR-draft-U19.md`; **the contract change and its persistence
  boundary await integrator / RE2-Astra acceptance** (the CR is still draft,
  not merged). Punch/count-in, clock drift and device qualification remain
  under the shared worker's existing behaviour and are not newly qualified
  here.
- Tests were not compiled or executed in this assignment; native file-picker
  interaction was only designed against Rune's existing `tx.open_file` /
  `resolve_file_dialog` test pattern and remains for independent replay. The
  offset preference file write path was designed atomically but its hardware/
  UI replay is likewise for the lead's build slot.
- The existing engine/CLI entry points are reused unchanged; their wider
  platform/device qualifications remain outside this row.
