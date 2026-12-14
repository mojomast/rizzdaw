# Verification

## Per-card checks (Linux)

Every card's handoff lists the exact commands it ran. The minimum depends
on what the card touched:

| Touched | Minimum |
|---|---|
| Any Rust | `cargo fmt --check`; `cargo clippy --locked --workspace --all-targets -- -D warnings`; the tests of every crate the card changed |
| `rizz-engine`, `rizz-dsp` or anything RT-reachable | Plus `cargo test --locked -p rizz-engine --test rt_safety --test routing_time --test transport`, with an allocation-guard test for the new path, and block-size invariance at 64/256/480/512/4096 |
| Persistence or extensions | Plus `cargo test --locked -p rizz-persist --features fault-injection`, and a round trip of every example project |
| CLI / agent ops | Plus `cargo test --locked -p rizzdaw-cli`, and `python3 scripts/check-mcp.py` when MCP descriptions change |
| UI | Plus `cargo test --locked -p rizz-ui -p rizzdaw`. GPU snapshots on Linux use the Linux references and never re-baseline the Windows ones |
| Content (presets, styles, samples) | The content validator for that content, plus `python3 tools/check-assets.py` |

## Milestone gate (orchestrator, on the integrated preview branch)

Run this after every merge into `preview/next-level-<milestone>` and before
any Windows handoff. Record the results in
`docs/evidence/next-level-<milestone>-linux.md`:

1. the full Linux gate ([linux-development.md](../linux-development.md));
2. `cargo test --locked -p rizz-persist --features fault-injection`;
3. the standalone journeys
   (`cargo test --manifest-path tests/journeys/Cargo.toml --features gui --locked`);
4. `python3 tools/check-renders.py`, `python3 tools/render-parity.py` and
   `python3 -B examples/factory/generate.py <cli> --check --render`;
5. the acceptance journeys for the milestone ([acceptance.md](acceptance.md)),
   in their automated form;
6. performance: R-PERF-01 throughput (from `benches/perf`, once Q1 gates
   it), the Forge fixture budget (V13), and a 60-minute null-audio soak with
   memory and handle samples (Q5 tooling);
7. once A6 exists, the agent eval harness, with results stored next to the
   evidence.

## Real-time review checklist (Astra reviewers)

- [ ] Nothing reachable from `Engine::process_block` allocates, locks,
      blocks, logs, panics, or does I/O. Check for hidden `Vec` growth,
      `format!`, `Arc` clones that drop the last reference, `HashMap`, and
      `String`.
- [ ] Per-voice and per-modulator state is preallocated at plan compile
      time, with a fixed maximum (voices, unison, slots, steps).
- [ ] Parameter changes are smoothed and stay stable under audio-rate
      modulation: no NaN or Inf, and denormals are handled.
- [ ] Musical-time phase is derived from transport ticks, and survives
      seeks, loop wraps and plan swaps without discontinuities beyond the
      documented smoothing.
- [ ] Plan swap carries DSP state across, or documents its reset.
- [ ] Block-size invariance and repeat-render determinism tests exist and
      pass.
- [ ] Offline range render equals the matching slice of the full render,
      where the packet requires it.
- [ ] CPU is measured against the card's budget, in a release build.
- [ ] Routing (B lane): every new edge (send, pre-fader tap, device key)
      goes through `Graph::build`'s single cycle check and `connect`'s
      latency compensation. Tap and key buffers are reserved at compile.
      v1 patches take the v1 arithmetic path, and the existing routing
      tests are unchanged.

## Review checklists

### Content and docs (Flash reviewer)

- [ ] Names are original, with no references to commercial products,
      presets or artists.
- [ ] Every preset or style loads through the validator, and renders
      non-silent, unclipped audio.
- [ ] Docs match the UI labels and CLI field names exactly.
- [ ] The assets policy holds.

### UI (Flash reviewer)

- [ ] Logic lives in the view-model, and the egui view only draws and
      forwards events.
- [ ] Every control has an accessible label, a tooltip from the parameter
      registry help text, and keyboard access.
- [ ] Text doesn't clip at 1280×720, or at 1024 px wide in compact layouts.

## Windows handoff

The Windows agent owns native verification. For each milestone, the
orchestrator writes `docs/handoff/next-level-<milestone>-windows.md`
containing:

1. the preview branch, its head SHA, and the list of integrated cards with
   their task numbers;
2. which commits touch RT code, vendored cpal, file formats or CRs (the
   high-risk list);
3. exact commands for the gate, journeys, probes, the soak and the
   audio matrix;
4. **native checks only a person or the Windows machine can do**:
   - listen to J1/J2 on real speakers;
   - Forge CPU at the device period;
   - UI at 1280×720 and at 125% and 150% scaling;
   - new effect editors with hosted plugins present;
   - MIDI keyboard input, if available;
   - J8: the mixer popped out onto a second monitor at a different
     scaling, focus and shortcuts, geometry restore with the monitor
     unplugged;
   - J7 (NL2): a real CLAP and VST3 sidechain plugin keyed from a kick;
5. snapshots expected to change, with reasons.

Don't publish releases from the Linux side. The Windows agent integrates,
verifies, tags and publishes after the owner approves.
