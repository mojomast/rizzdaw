# T · Tempo, meter and the clip launcher

Read [README](README.md), [context.md](context.md) §2 (Time), SPEC R-P2-03,
and `crates/rizz-core/src/time.rs`. Today: 4/4 only (`BEATS_PER_BAR`), PPQ
960, `ConstantTempoMap`. T1 and T3 change contracts and need **owner
approval of their CRs** before implementation (`cr: "owner"`).

## T1 — Tempo and time-signature map (Astra, owner CR)

- **Design** a `TempoMap` behind the existing `TimeMap` trait:
  - piecewise segments of constant tempo or **linear ramps in BPM**;
  - a time-signature list (numerator 1–32, denominator 1/2/4/8/16) placed on
    bar boundaries;
  - exact tick ↔ frame conversion. A ramp needs the integral of the tempo
    curve: give closed forms and a rounding policy;
  - bar/beat ↔ tick conversion that honours meter changes.
- **Compatibility:** projects without a map behave exactly as today. Old
  readers get a documented fallback (the first tempo, as a constant).
- **Ripple effects, enumerate and test each:**
  - automation tick → frame;
  - the delay effect's synced time;
  - V4/M1 synced phase (ticks stay the source, so phase stays correct, but
    the frame rate of change varies);
  - Inspire's arp step frames (`Voice::prepare` takes a constant `bpm`:
    decide whether it uses tempo at note-on, as today, or follows ramps);
  - stretch and warp;
  - clip launcher quantization;
  - the metronome and count-in;
  - MIDI and SMF import/export tempo events;
  - review and range renders.
- **Deliverables:** the CR draft (owner approval required), the core
  implementation after approval, persistence and migration, and engine
  wiring.
- **Tests:**
  - the J6 ramp onset test (±1 frame);
  - every example project renders bit-identically with no map;
  - a 7/8 bar has 3,360 ticks;
  - a round trip of tick → frame → tick is exact on segment boundaries.

## T2 — Tempo and meter lanes, UI and CLI (Flash)

Depends on T1 and U0.

- A tempo lane above the arrangement: points with Step or Ramp shape, and
  meter markers.
- Extend the CLI `tempo` op with a `map` form,
  `[{"bar":1,"bpm":140},{"bar":25,"bpm":140,"ramp_to":150,"until_bar":33},{"bar":17,"meter":"7/8"}]`,
  keeping `{"bpm":N}` exactly as today.
- Tests: CLI validation; lane view-model; plan/apply/reopen.

## T3 — Clip launcher (Astra, owner CR)

Design and engine:
- a scene × track grid of clip slots (audio, MIDI or drum patterns),
  stored as a project extension `org.rizzdaw.launcher` v1;
- launch quantization (none, 1/16 … 8 bars);
- per-clip loop and **follow actions** (next, previous, random seeded,
  stop) with chances;
- legato launch;
- scene launch;
- stop buttons.

The engine schedules launched clips from **messages** carried in
preallocated queues (no allocation on the RT thread), with sample-accurate
starts on the quantization grid. Arrangement playback and the launcher
coexist per track: the launcher overrides the arrangement until "back to
arrangement".

Deliverables: the CR draft (owner approval), the engine scheduler in
`crates/rizz-engine/src/launcher.rs`, and tests:
- a launch quantized to 1 bar starts on the next bar line (exact frame);
- follow actions repeat for the same seed;
- the allocation guard;
- capture-to-arrangement equals the launched playback (PCM).

## T4 — Launcher UI and capture to arrangement (Flash)

Depends on T3 and U0. A grid view: launch, stop, scene column, clip colours
and a progress ring. Keyboard launch: arrow keys, then Enter. **Capture**
writes what was played into the arrangement as one undo step. Tests:
view-model tests; capture equality with the T3 harness.

## T5 — Time editing across tracks (Flash)

First, **check what exists** in [sections.md](../sections.md) and
[flow-arrange.md](../flow-arrange.md). Then add what's missing:
- **insert bars** and **delete bars** at a position across all tracks,
  moving clips, automation, markers and modulator data;
- **duplicate section**, with the same coverage.

One undo step each. Tests: every timeline-anchored data type moves
consistently, and clips crossing the edit point split correctly.
