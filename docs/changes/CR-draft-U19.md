# U19 / UI01-ALIGN — future-take capture offset and timing-review Apply

## Status

Draft, 2026-12-23. Task U19 (issue #189), owner UI01-ALIGN. Approver pending
(integrator, with RE2/Astra sign-off for the capture-offset contract). The
implementation is present on `task/s1-ui01-u19-wav-timing` only; it is not
merged and has not been compiled or tested in the authoring slot.

## Reason

The read-only U19 timing review (`docs/rune/u19-wav-timing.md`) measures lag
with the existing engine comparator and proposes a whole-ms future-take offset,
but Rune had no capture-offset setting and no explicit apply path:

- `controller::record::Settings` had no `offset_ms` field, and
  `controller/record/native.rs` always left the shared worker's
  `Preferences.offset_ms` at its default 0. An Apply control would have had
  nowhere honest to write.
- Classic already defines the reference behaviour: “Use correction” is only
  applied after an explicit click, replaces the current future-take offset
  (never adds), rounds `correction_ms()` to whole ms and clamps to ±1000 ms;
  existing takes stay put; audio before project start is trimmed by the shared
  worker. Input preferences are saved separately from the project.
- The U19 review must remain read-only until the musician clicks Apply, and
  Apply must refuse stale, missing or mismatched sources without partial
  writes.

## Old behaviour

- `controller::record::Settings` fields: `device`, `channel`, `stereo`,
  `count_bars`, `through_take`, `volume`, `length`, `passes`; `Default` had no
  offset; `Settings::plan` validated passes/length only. `native::open` built
  `Preferences` with `..Default::default()` so `offset_ms` was always 0.
- `controller::timing::Report` was `{ alignment }`, `Copy`, with
  `Report::measure(reference, recorded)` reading two WAVs and
  `proposed_offset_ms()` returning display-only advice. No method applied or
  persisted it; no source identity was retained.
- `docs/rune/u19-wav-timing.md` recorded the capture-offset interface as a
  blocker and intentionally offered no Apply control. Rune had no persisted
  recording offset preference.
- Studio timing review cleared its report when either file was chosen, ran
  `Report::measure` on a worker thread, and displayed status/detail/note; it
  never mutated settings, the document, history or WAV files.

## New behaviour

### Additive controller contract

1. `controller::record::MAX_OFFSET_MS: i32 = 1000` (re-exported as
   `controller::timing::MAX_OFFSET_MS` to keep the existing public path).
2. `controller::record::Settings` gains `pub offset_ms: i32`, default `0`.
   `Settings::validate_offset(offset_ms) -> Result<(), String>` accepts
   `-1000..=1000` and rejects anything else (`Recording offset must be within
   ±1000 ms`). `Settings::plan` validates it before any worker is opened, so an
   out-of-range setting is refused without consuming the armed take.
3. `controller/record/native.rs` copies `settings.offset_ms` into the shared
   worker `Preferences.offset_ms` for future takes. The shared desktop capture
   worker (`apps/rizzdaw/src/capture/worker.rs`, `progress.rs`) is reused
   unchanged: its existing rule applies the offset to future takes, including
   its existing punch/count-in edge anchoring and pre-project-zero trim. No
   engine, DSP, audio-IO, CLI or `rizz-core` contract is changed.
4. `controller::timing::SourceStamp` records a reviewed WAV's path, byte
   length and BLAKE3 digest. `Report` now carries `alignment`, `reference` and
   `recorded` stamps and is `Clone` (not `Copy`, because it owns a path and
   digest); `pub alignment`, all text/formatting methods and
   `proposed_offset_ms()` remain unchanged. `Report::measure` captures both
   stamps before alignment and re-verifies them afterwards, refusing a WAV
   changed while the review was running. Neither path is ever written.
   `Report::reference_path()`, `Report::recorded_path()` and
   `Report::verify_sources()` expose the stamps; verification refuses missing,
   empty or changed files with role-specific text and reads only.
5. `controller::timing::Applied { previous_ms, offset_ms }` and
   `Report::apply_with(&self, settings: &mut Settings, persist: impl FnOnce(i32)
   -> Result<(), String>) -> Result<Applied, String>`:
   - re-verify both source stamps (missing/empty/changed → error, before any
     callback or mutation);
   - compute `proposed_offset_ms()` (`round()` of `correction_ms()`, clamped to
     ±`MAX_OFFSET_MS`), validate the ±1000 ms bound;
   - call `persist(replacement_offset)` before mutating anything; any `Err`
     from `persist` returns immediately and leaves `settings.offset_ms` at its
     previous value;
   - on success set `settings.offset_ms = replacement_offset` (replacement, not
     addition) and return `Applied { previous_ms, offset_ms }`.

### Semantics of the target state

- **Which take/file is affected:** none of the existing recorded takes, clips,
  media PCM, WAV files, project document, engine/audio state or selection are
  affected. The only state changed is `Settings.offset_ms` for *future* takes
  (and the separate user-local preference file). During Apply both reviewed
  WAVs and any existing media remain byte-identical.
- **Undo/redo:** because no document or audio state changes, Apply creates no
  undo/redo entry and does not advance `document_revision` or dirty state.
  Existing undo/redo history is untouched, and undo/redo after Apply leaves
  the applied offset in place. A future request to shift an existing recorded
  take/clip in the document would be a different, undoable edit and requires
  its own CR.
- **Persistence/reopen:** the offset is a user-local preference in Rune's
  profile directory (`<paths.local>/recording-offset.txt`, a single whole-ms
  integer), written atomically by `studio/record/offset::save` (create-new
  temp file, `sync_all`, rename; temp cleaned on failure). It is independent
  of `.rizz` project saves: no project schema or migration change. The loader
  clamps out-of-range values to ±1000 ms and treats missing/malformed values
  as 0, matching Classic preference load. `Studio::new` restores it outside
  tests; tests call the same `record::restore_offset` helper with an isolated
  profile directory. Saving/reopening the project preserves its document and
  existing takes while the preference restores separately.
- **Range and rounding:** whole milliseconds, `correction_ms().round()` then
  clamp to ±1000 ms, matching the existing report and Classic’s manual/Use
  correction control. Negative offsets shift future takes earlier (audio
  before project start is trimmed); positive offsets shift later; the shared
  worker retains its existing count-in/punch/pre-zero-trim behavior.
- **Refusal and no partial writes:** Apply refuses and leaves
  `Settings.offset_ms`, the profile file, document, history, audio and all WAV
  files unchanged when:
  - there is no completed successful report;
  - either WAV was deleted, emptied, replaced or modified after measuring
    (BLAKE3/byte length mismatch, including same-size replacement);
  - rates mismatched at measure time (no report was produced);
  - the review context is stale: selection paths differ, session id changed,
    document revision changed, or capture route (`device`, `channel`,
    `stereo`) changed since measuring;
  - the ±1000 ms validation fails; or
  - writing the preference file fails (e.g. profile path is not a directory).
  A failed UI Apply clears the actionable report and shows the refusal text;
  the musician must measure again.

### Studio timing-review Apply flow

- Measuring and reviewing remain read-only. `State` retains the worker
  result, a `Guard` snapshot captured at measure start (session, document
  revision, input device/channel/stereo), and the last applied confirmation.
- After a successful report, the section offers an explicit `timing-apply`
  control (`Apply {offset:+} ms`) **only** when the report is successful and
  the context guard still matches the current selection/session/revision/route.
  Stale context keeps showing the measured numbers but hides Apply and shows
  “Review stale: … Measure again; nothing applied.” Choosing either file or
  starting a new measure clears the report/Apply state.
- Clicking Apply calls the controller `Report::apply_with` with the atomic
  preference writer. On success the report is cleared, the section shows
  `timing-applied` (“future takes +old → new ms”) and the footer notice
  confirms the saved future-take offset with existing takes/WAVs unchanged.
  On refusal the footer shows `Timing offset not applied: …` and `timing-error`
  appears; no partial write occurs.
- No auto-apply exists, and review/measure never writes the preference file or
  changes the offset.

## Affected crates and tasks

- `experimental/rune` only: `controller/record.rs` (Settings field, bound,
  validation), `controller/record/native.rs` (propagate to shared worker
  preferences), `controller/timing.rs` (stamps, apply contract), new
  `studio/record/offset.rs` (atomic preference load/save), `studio/record.rs`
  (module + restore/save helpers), `studio/record/timing.rs` (Apply UI/guard),
  `bin/studio.rs` (startup restore call), plus `docs/rune/u19-wav-timing.md`
  and this CR.
- Reused unchanged: `apps/rizzdaw/src/capture/{worker,progress,timing,panel}.rs`
  via the existing `#[path]` shared modules; `rizz-engine::alignment`;
  `rizzdaw-cli` alignment entry points.
- No `rizz-core`, `rizz-engine`, `rizz-dsp`, `rizz-media`, `rizz-persist`,
  `rizz-audio-io`, workspace root or `Cargo*` file changes. No integrator-owned
  file needs editing for this draft.

## Compatibility impact

- Source-additive for `controller::record::Settings` (`offset_ms` default 0;
  struct literals need the new field or `..Default::default()`). No serde or
  wire format for recording settings existed in Rune.
- `controller::timing::Report` loses `Copy` (now `Clone`) because it owns the
  reviewed path/digest stamps; its public `alignment` field and all existing
  methods/formatting are unchanged. `Report::measure` now also reads/hashes
  both WAVs (still read-only, worker-thread work).
- `rizzdaw_rune::controller::timing::{SourceStamp, Applied}` and
  `Report::apply_with`, `Report::verify_sources`, `Report::reference_path`,
  `Report::recorded_path`, `Settings::validate_offset` are additive.
- New optional user-local text file `recording-offset.txt` under Rune’s
  existing local profile directory. Missing file keeps offset 0; malformed
  values fall back to 0; out-of-range values clamp to ±1000 ms. No `.rizz`
  container/schema/migration change (`R-FILE-04` not triggered).
- Future Rune captures honor `Preferences.offset_ms` as the shared worker and
  Classic already do; existing takes and media are never modified.

## Checks to rerun

Not run in the authoring slot (build slot owned by lead; no cargo/build/test/
clippy executed).

- Full gate: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1`
  (plus `cargo test -p rizz-persist --features fault-injection` for the repo
  gate) — note `scripts/check.ps1` does not cover the standalone
  `experimental/rune` workspace, so run its targeted checks too.
- Targeted Rune checks (with features):
  - `cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::timing::tests:: -- --test-threads=1`
  - `cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::record::tests:: -- --test-threads=1`
  - `cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio record::timing::tests:: -- --test-threads=1`
  - `cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio record::offset::tests:: -- --test-threads=1`
  - `cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio record::header::tests:: -- --test-threads=1`
  - `cargo check --locked --manifest-path experimental/rune/Cargo.toml --all-targets --features workspace-experimental,manifold-experimental`
  - Also build the bin without features (`--bin studio`, as `scripts/package.ps1`
    does) to verify the offset preference restore/load path compiles.
- Native capture worker propagation is compile-checked only in this change;
  hardware/loopback capture with non-zero offset remains for independent
  platform qualification (no device opened here).

## Status

Draft · 2026-12-23 · awaiting integrator / RE2-Astra review. Not merged.
