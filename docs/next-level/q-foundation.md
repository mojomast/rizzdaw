# Q · Foundation carry-over

These are the open items from the Windows audits of 0.7.0–0.9.0
([windows-foundation-integration.md](../evidence/windows-foundation-integration.md),
[windows-core-090.md](../evidence/windows-core-090.md)). Fix them first so
new work lands on solid ground. Windows-only behaviour is implemented here
and **verified by the Windows agent** through the handoff.

## Q1 — Gate the standalone manifests (integrator)

- Add `cargo check --locked --manifest-path benches/perf/Cargo.toml` and
  `cargo check --locked --manifest-path tests/journeys/Cargo.toml
  --features gui` to `scripts/check.ps1` and the Linux gate.
  `benches/perf` stopped compiling after Inspire grew `BuiltinKind`, and no
  gate noticed.
- Replace the `_ => unreachable!()` fixture arm in
  `benches/perf/src/fixture.rs` with explicit per-kind parameters supplied
  by the callers.
- Add one Inspire processor (Reverb) and one dynamics processor (Multiband)
  to the fixture, under a new fixture name, so the existing R-PERF-01
  numbers stay comparable.

## Q2 — WASAPI cycle tests that can fail (Flash)

Owns `crates/rizz-audio-io/tests/wasapi_cycles.rs` and
`wasapi_cpal_raw.rs`. These are Windows-only `#[ignore]` tests; Windows
verifies them.

- `wasapi_drop_without_close_is_clean`: add an assertion, and use
  `saturating_sub` instead of `after - baseline`, which panics on underflow
  in debug builds.
- Replace "+10 slack over 100 cycles" with a **two-phase slope**: measure
  after 50 and after 150 cycles, and assert they're equal (±2).
- **Rejected configuration that reaches cpal:** the current test uses
  `no-such-endpoint-id`, which fails in `AudioIo::open` before cpal is
  called. Add a raw-cpal case that makes `Initialize` fail inside the
  worker, for example a capture stream with an unsupported channel count.
- **Input direction:** add cycles for `build_input_stream` (raw) and for
  the capture path's start-then-immediate-stop (`apps/rizzdaw/src/capture/`).

## Q3 — Vendored cpal register and the realtime-denied mapping (Flash, Astra review)

- In `vendor/cpal/RIZZDAW-PATCHES.md`, record that the MMCSS handle fix is a
  backport of upstream cpal `68f6f75` (2026-10-19, "fix(wasapi): revert
  MMCSS registration when the audio thread exits"), not an upstream
  candidate.
- In `vendor/cpal/src/host/wasapi/stream.rs`
  (`boost_current_thread_priority`): when both MMCSS and `SetThreadPriority`
  fail, report `RealtimeDenied` instead of `BackendError`. Today, capture
  treats `BackendError` as fatal (`apps/rizzdaw/src/capture/device.rs`).
- Update the patch hash and run `python3 tools/check-cpal.py`.

## Q4 — Portable deterministic math (Astra)

- Renders differ between Windows and Linux by up to 13 LSB, because libm
  differs between platforms (MSVC UCRT and glibc, and possibly CPU-dependent
  code paths).
- Add `crates/rizz-dsp/src/math.rs`: deterministic `sin`, `cos`, `tan`,
  `exp`, `exp2`, `ln`, `log10`, `powf` and `tanh`, backed by the pure-Rust
  `libm` crate (already in `Cargo.lock` transitively; the integrator adds
  it as a direct dependency) or by documented polynomial implementations.
- **Prove it:** render the showcase songs as float32 on Linux, and record
  for the Windows handoff that Windows output must match byte for byte.
- **Performance:** measure the cost on R-PERF-01. Choose per call site
  whether the render path needs portability. The audio thread can use it
  everywhere if the cost is under 3%.
- **Deliverables:** the module, red tests (bit patterns for known inputs),
  a migration guide for Q8, and a **decision note** on the render hash
  policy for the owner.

## Q5 — Soak instrumentation (Flash)

Owns `apps/rizzdaw/src/audio/soak.rs` and `tools/check-soak.py`.

- **Record better metrics:** record `PrivateUsage` or `PagefileUsage`
  (from `PROCESS_MEMORY_COUNTERS`) and the process **handle count** on
  Windows, and RSS plus open file descriptors on Linux, every 10 seconds.
  Working set isn't a leak signal, because Windows trims it.
- **Commit the report:** the JSON report path is part of the evidence. Add
  a `--report-to docs/evidence/soak/<name>.json` option, and have the
  checker reject reports without these fields.
- Add a slope estimate (MB/hour, by least squares) to the checker output.

## Q6 — Low-latency shared mode (Astra; Windows-verified)

- The vendored cpal uses `IAudioClient::Initialize` in shared mode, so every
  endpoint runs at the engine's 10 ms period (480 frames at 48 kHz).
  R-PERF-04 (256 frames) can't be met on any hardware through that path.
- Add an **opt-in** low-latency path through
  `IAudioClient3::InitializeSharedAudioStream`, with the period from
  `GetSharedModeEnginePeriod`.
- Extend the period probe to list every endpoint, not just the default.
- Behind a setting, with fallback to the current path.
- **Owner decision:** whether to propose a spec amendment of R-PERF-04 to
  "the device's shared-mode period", or to require this path.
- Record it in the patch register.
- Linux can only type-check this; Windows verifies it.

## Q7 — Recording acceptance journey (Flash)

Owns a new `tests/journeys` case. Script the open handoff item: punch-record
bars 3–7 at 120 BPM / 48 kHz with count-in Off, 1 and 2 bars, using the
null/fake capture device. Assert:
- destination frame 192,000;
- the pass length;
- that count-in audio is absent from the takes;
- that the gap sidecar is empty for clean input and lists the injected gap
  for a faulted input;
- "Overdub here" at bar 5 lands at frame 384,000.

## Q8 — Migrate render-path call sites to portable math (Flash)

Depends on Q4. Mechanically replace the transcendental calls in
`crates/rizz-dsp/src` and `crates/rizz-engine/src` with the Q4 module
(roughly 95 call sites at v0.9.0), as Q4's migration guide directs.

- Do one module per commit.
- After each commit, Linux renders must still match the *new* Q4 reference
  hashes, which Q4 records.
- Inspire's tables are built once with `sin`, so they switch too. Document
  that this intentionally changes Linux hashes **once**, under the Q4
  policy decision.
- **Stop if the owner hasn't approved the policy.**
