# WSP2 · Round 11 C · callback evidence boundary

**One lifecycle check on the [assigned R test host](wsp2-r11-convergence.md#queue-and-admission-order); reliability remains HOLD.** Source review only, 22 Dec 2026. No invalid assertion found for the intended stepped run. Discovery and execution are **NOT RUN**. The [R11 source](wsp2-r11-execution.md) inspected with `git show db0d2fe75:<path>` is `db0d2fe7593973694ee523a9707296ea6106b804`, tree `a3e4d1161e78dc0677d163ca49cfea6582018343`, parent `6114c69e1c82ef286e756bf595c30e7880e6f968`. Against [Forge C](wsp2-qualification-d39538b44.md), the scoped `git diff --stat d39538b44 db0d2fe75` for Rune controller/audio, monitor, native recorder, shared capture worker, engine and audio I/O showed only 58 added lines in `controller/audio/mixed_callback.rs`. C's preserved binaries lack this test.

## Before spending the slot

`experimental/rune/src/controller/audio.rs:154–155` requires `test` and `manifold-experimental`. The [RW26 sheet](rw26-callback.md) runs four **other** names; a `studio_mixed_callback` filter misses this sibling. Use the assigned guarded Rust 1.100.1 locked release Rune **lib test** (`experimental/rune/Cargo.toml`, `-j1`, both experimental features), not Studio or root engine tests. Preserve clean triple and executable SHA-256/bytes before and after. On that same binary require exactly one matching `: test` listing before invoking once:

```bash
name=controller::audio::mixed_callback::mixed_stream_generation_and_retirement_receipts
"$bin" "$name" --exact --ignored --list
"$bin" "$name" --exact --ignored --nocapture --test-threads=1
```

Require exit 0, one passed, none failed/ignored and the `mixed_stream` record. Zero discovery is void. The record precedes the final assertions. No timing sweep.

## What a pass would establish

* `mixed_callback.rs:580–636`: fake stereo device, 48 kHz, 128 warmups **before** binding `CallbackTiming`, then 256 manually stepped calls of 256 frames. The installed counting allocator guards all 384 renders on the calling thread only. The new `[0.; FRAMES * 2]` defaults to **f64** in generic `render`, supported by `convert.rs`; `fake.rs:265` advertises F32 and the timed workload uses `0f32` (line 363). Valid lifecycle coverage, no matching F32 conversion or signal-quality claim. Use `0f32` on a separately pinned revision only if parity is required.
* `rizz-audio-io/src/{backend.rs:135–170,bridge.rs:55–60,90–109,io.rs:183–225,628–636,timing.rs:57–65,114–144}`: one non-null driver binding, 256 recorded services, fixed size 256, zero busy-slot skips since binding, uninterrupted. Ordinary `AudioIo::drop` deactivates and drops the stream; it does **not** advance the driver generation. Reprepare, switching to null or replacing the probe would interrupt it. Post-drop `fixed_size()` is therefore valid. Busy-slot silence bypasses service counting and is distinct from an xrun. Serial stepping creates no deliberate slot contention.
* Mute/unmute at steps 96/112 bypass the fast parameter path and submit distinct plans (`controller/audio.rs:488–513,556–577`). After every step the last completed block's installed **plan** generation must equal the controller pin, including stopped blocks (`rizz-engine/src/engine.rs:703–719`, `handle.rs:111–123`). This is neither driver generation nor a fresh seek/rolling receipt. Final status requires zero missed plans and no fault reset. The two replaced plans must have zero strong owners after teardown. Only rate, callbacks, skips, interruption and `observed_live_max` are printed.

## What stays open

* **Queue:** `observed_live_max` counts the two old plans still strongly owned at post-render samples (0–2). The collector can pop before observation or still hold a popped plan. Neither weak counts nor cumulative drops measure occupancy, drain latency or destruction thread. Two swaps cannot stress the 64-entry retire queue (16-entry submission queue). Full retirement can hold a plan and delay later installations; missed plans also include incomplete installation (`engine.rs:735–815`). `audio/wet_tests/retire.rs:22–86` separately exercises saturation with a controlled consumer, not a live high-water measurement.
* **Stop:** step 192 silences the monitor and queues Stop; step 196 checks stopped after four calls before seek/play. The 240-frame fade is not a wall-time or join bound. The fake stream has no playback worker; the null timer joins during setup (`io.rs:557–559`, `null.rs:98–114`). The collector polls every 5 ms, drains and joins on drop without timeout (`handle.rs:267–322`). This test does not time teardown. C's `fixture_drop_ns` brackets aggregate destruction only. Recording is absent: `controller/record/native.rs:296–328` signals stop, polls completion or joins on drop; shared `apps/rizzdaw/src/capture/worker.rs:215–262` still closes streams and finishes the sink. No stop-to-join bound follows for either worker.
* **Deadlines:** bridge service totals/misses exist but are neither printed nor asserted here; neither is `status.xrun_count`. Engine load, backend xruns and RW26 outer wall time have different boundaries. C's controlled ordinary loop misses (7.94/6.99 ms vs 5.33 ms) occurred outside scripted swaps. Zero misses in the separate scheduler-probed series cannot explain or cancel them. No wake jitter, hardware underrun, per-miss CPU attribution or strict R-PERF-04 evidence.

**Disposition:** credit only the exact lifecycle receipt if green. Before promotion require bounded native deadline/skip evidence and explicit owner disposition of residual risk. If queue or shutdown bounds are required, separately observe queue transitions and bracket each relevant stop request through completed join off RT. No DSP or buffer change follows from these observations.
