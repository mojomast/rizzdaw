# U19 · WAV timing review (issue #189)

Review base: `6bae058e5e00c35759c3370ff4ca6301f095e856` on
`task/s1-ui01-u19-wav-timing`. Scope: read-only WAV timing review using the
existing engine comparator and generated files only. No input capture,
recording-device access, engine/DSP/audio contract change or offset application.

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
  (`round()` then clamp ±1000 ms) for display only. There is no apply method,
  no capture import and no engine/DSP/audio contract change.
- `experimental/rune/src/studio/record/timing.rs`: Record-page section mounted
  below the MIDI section. Two WAV pickers (`tx.open_file`), “Measure delay”
  running `Report::measure` on a worker thread (`rune-timing-review`), and a
  report surface showing `timing-status`, `timing-detail` and
  `timing-apply-note`. The worker is joined from `record::timing_poll`, wired
  into `Studio::poll`; no input or device is opened. There is deliberately no
  Apply/Use correction control. The note states that nothing is applied and
  existing takes, offsets and WAV files stay unchanged.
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
`timing-detail`, `timing-apply-note` text and no `timing-apply` control, and
asserts the document `Arc` is pointer-identical, revision and dirty state are
unchanged, and both WAV byte vectors are unchanged. It targets the estimated
timing worker with a bounded 10 s test deadline; physical capture is not
involved.

## Tests written (not run in this environment)

Compilation, cargo test and clippy were not run here (no build slot; no
cargo build/test/clippy). Lightweight checks only: `rustfmt` on changed files
and `git diff --check`.

- `experimental/rune/src/controller/timing.rs`:
  - `generated_wavs_report_known_lag_inverted_polarity_and_do_not_write`
  - `generated_same_polarity_early_cue_reports_negative_lag_and_positive_offset`
  - `mismatched_rates_are_refused_without_a_report_or_file_change`
- `experimental/rune/src/studio/record/timing.rs`:
  - `mounted_record_page_reviews_known_lag_and_polarity_without_side_effects`
  - `missing_file_and_mismatched_rate_are_refused_without_a_report`
- `apps/rizzdaw-cli/tests/alignment.rs`:
  - `early_same_polarity_pair_reports_positive_offset_without_inverting`

Suggested commands for the lead/build slot (not executed here):

```text
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::timing::tests:: -- --test-threads=1
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio record::timing::tests:: -- --test-threads=1
cargo test --locked -p rizzdaw-cli --test alignment
cargo check --locked --manifest-path experimental/rune/Cargo.toml --all-targets --features workspace-experimental,manifold-experimental
```

## Interface and receipt for RE2/Astra before correction application

Correction application is **not implemented** and is not authorized by this
row. Before any apply path:

1. RE2/Astra must agree on the capture-offset contract and timing scope
   (including punch/count-in interaction, clock drift limits, and whether
   existing engine/audio contracts need a CR). No engine/DSP/audio contract
   is changed here.
2. Rune capture currently has no offset field in
   `controller::record::Settings` and hard-wires the shared worker preference
   to 0 in `controller/record/native.rs`. An apply path would need:
   - a validated `offset_ms` (or equivalent) in capture settings, default 0,
     bounded to ±1000 ms like Classic;
   - propagation through `record/native.rs` into the shared worker
     `Preferences.offset_ms` for future non-punch takes (punch behavior needs
     the agreed rule);
   - an explicit user action after a fresh valid report (never auto-apply),
     replacing rather than adding to the current offset, with existing takes
     and media preserved and persistence of preferences kept separate from
     project save;
   - stale-report refusal if either WAV, session, project revision or selected
     route changed, plus an explicit cancel that leaves the offset alone.
3. Receipt to attach for that future change and for this review: issue #189,
   owner UI01-ALIGN, base/head/tree/parents, touched paths, feature/build
   command and artifact identity, fixture WAV SHA-256 digests with expected vs
   measured lag/polarity, existing project bytes/PCM/take IDs before and after,
   applied-offset before/after (replacement not addition), stale/ambiguous
   refusal result, and remaining limitations (no physical loopback/device
   qualification here).

## Boundaries and blockers

- No input capture, recording-device enumeration/opening, loopback probe,
  file mutation, history edit or offset application was added.
- Apply/Use correction is blocked on the capture-offset interface above and
  RE2 agreement; the read-only surface intentionally offers no Apply button.
- Tests were not compiled or executed in this assignment; native file-picker
  interaction was only designed against Rune's existing `tx.open_file` /
  `resolve_file_dialog` test pattern and remains for independent replay.
- The existing engine/CLI entry points are reused unchanged; their wider
  platform/device qualifications remain outside this row.
