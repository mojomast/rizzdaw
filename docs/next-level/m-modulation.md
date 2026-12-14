# M · Modulation everywhere

Read [README](README.md), [context.md](context.md) §2 (Modulation and
automation) and §4.3, [verification.md](verification.md), and
[flow-automation.md](../flow-automation.md) and [rizz-rack.md](../rizz-rack.md).

**The goal:** any registry parameter on any native device, rack macro or
Forge instrument can be moved by a tempo-synced modulator, automated over
time, or both. Automation sets the base value; modulation offsets it. Wobble
then becomes something you can put on any sound (a reese, a pad, a
drum bus) without touching the instrument.

## M0 — Modulator infrastructure design and CR (Astra)

Write `docs/modulation-design.md` and a CR draft. Owner pre-approved scope.

- **Model:** a per-track `org.rizzdaw.modulators` v1 extension. Up to 8
  modulators per track, each with a source type and up to 8 targets. A
  target is `(device id, parameter key, depth, polarity)`, or a rack macro,
  or a Forge parameter. The source types are:
  - `lfo`: from `rizz-dsp::motion::lfo`, V4;
  - `steps`: M1;
  - `follower`: M1. It takes its key input from another track and reuses
    the mix-map sidechain plumbing where possible;
  - `random`: M1.
- **Composition order:** automation value → modulation (summed, in
  normalized space) → the parameter's taper → smoothing. Document clamping.
- **Evaluation:** in the engine at a fixed sub-block, ≤ 32 frames, aligned
  to absolute frame positions so results don't depend on block size.
  Global, not per voice. Forge per-voice modulation stays inside Forge.
- **Interaction with existing lanes:** effect-lanes v1 and mix-map lanes keep
  their meaning. Document what happens when a target is removed (it goes
  dormant, like lanes).
- **Deliverables:** interfaces and red tests for M1/M2; the JSON schema in
  `docs/schema/`; the CR draft.

## M1 — Modulator DSP library (Flash, Astra review)

Owns `crates/rizz-dsp/src/motion/{steps.rs,follower.rs,random.rs}`. The
LFO comes from V4.

- **steps:** 2–64 steps, each with value (−1…1), glide 0–100% and
  probability. Synced rate by division. Swing 0–60% applies to odd steps.
- **follower:** attack 0.1–500 ms, release 1–2000 ms, gain −24…+24 dB, and
  an optional band-pass focus (one V2 SVF), so a kick follower ignores
  hats.
- **random:** smooth or stepped, rate by division, and a seed derived from
  the track id and the modulator index. It's deterministic.
- **Tests:**
  - steps land exactly on division boundaries;
  - glide at 100% reaches the next value at the next step boundary;
  - the follower reaches −3 dB of a step input in the stated attack time
    (±5%);
  - random repeats for the same seed and tick.

## M2 — Engine wiring (Astra)

Owns new `crates/rizz-engine/src/modulators.rs` and its tests. The
integrator wires `plan.rs` and `render.rs`.

- Compile modulator extensions into plan data.
- Evaluate per sub-block on the audio thread, without allocation.
- Apply to the built-in parameter blocks the same way effect automation
  writes them (`automation.rs`), and to rack macros and Forge parameters.

Tests:
- block-size invariance;
- a transport-synced LFO on Filter cutoff produces the same PCM after a seek
  as in continuous play from the start;
- a modulator plus an automation lane on the same parameter sums as
  specified;
- removing the target device makes the modulator dormant without errors;
- the allocation guard holds with 8 tracks × 8 modulators × 8 targets.

## M3 — Rack macro lanes (Flash)

Owns `crates/rizz-engine/src/rack/` macro lane evaluation (a lease shared
with M2's integrator wiring) and the rack UI lane list in
`apps/rizzdaw/src/session/rack/`.

This adds a recorded macro lane: the `effect-lanes` point and shape format,
targeting `rack.macro.<n>`. Write modes are as in Flow automation. Tests: a
macro lane drives the mapped parameters identically to moving the macro by
hand; undo restores the lane in one step.

## M4 — Instrument parameter automation (Flash)

Depends on V9 and M2. Owns the automation selector updates for `forge.*`
targets, in `apps/rizzdaw/src/studio/automation*` or the Flow automation
editor files named in [flow-automation.md](../flow-automation.md).

Make Forge parameters selectable in the automation editor, with **Use last
touched control** support. Tests: create a lane on `forge.filter1.cutoff`,
play it, and match an offline render; the selector lists only automatable
continuous keys.

## M5 — Agent ops: `modulate` and a general `automate` (Flash)

Owns `apps/rizzdaw-cli/src/agent/edit/modulate.rs`,
`apps/rizzdaw-cli/src/agent/edit/automate.rs` and the tests. The catalog
entries go through the integrator per [context.md](context.md) §4.2.

- **`modulate`:**
  `{"op":"modulate","track":"Bass","source":{"type":"lfo","shape":"sine","sync":"1/8T","retrigger":"transport"},"targets":[{"device":"Filter","param":"freq_hz","depth":0.7}]}`.
  It also accepts `"steps"` with an array of values, and `"follower"` with
  `"from":"Kick"`.
- **`automate`, extended without breaking the existing 3 lanes.** New form:
  `{"op":"automate","track":"Bass","target":"device:Filter/freq_hz"|"forge:filter1.cutoff"|"rack:macro.1","points":[…]}`.
  It also takes a **generator**:
  `{"shape":"sine|triangle|ramp_up|ramp_down|square|steps","from_tick":0,"to_tick":15360,"period":"1/4","min":0.2,"max":0.9,"steps":[…]}`.
  That expands to points, under the 1,024-point limit or with a clear error.
- **Tests:**
  - every rejection path;
  - a generator expands to the exact expected points for the given
    tempo-free ticks;
  - plan/apply/reopen;
  - the old `lane: volume|pan|cutoff` form is unchanged byte for byte.

## M6 — Modulation UI (Flash)

Depends on M2 and U0. Owns `crates/rizz-ui/src/views/modulation/` and its
view-model.

- A track **Modulators** panel: add LFO, Steps, Follower or Random, with a
  shape and step editor.
- **Assignment:** drag a modulator onto any knob, or right-click a knob and
  choose Modulate with… A coloured ring on the knob shows the modulation
  range and moves live. Alt-drag adjusts depth. Right-click removes the
  assignment.
- Keyboard-accessible alternatives for all of it.
- Tests: view-model tests for assign, depth and remove; snapshots.

## M7 — LFO rate patterns, the "talking" wobble (Flash, Astra review)

Owns `crates/rizz-dsp/src/motion/rate_pattern.rs` and its tests. It plugs
into V4's LFO and M1's modulators.

The **rate pattern** is the signature dubstep gesture: the wobble rate
changes on the beat (1/4 → 1/8 → 1/8T → 1/16 …).

- A rate pattern is 1–32 steps. Each step has a length (a division, usually
  1 beat) and a **rate division** (or "hold" for a static value).
- The LFO's phase resets at each step boundary, by default to keep the
  attack of each wobble on the beat. Continuous phase is an option.
- It's available as an LFO option in Forge (`lfo<n>.pattern`), in M-lane
  modulators, and in the `wobble` agent op (A7).
- **Tests:**
  - pattern `[1/4, 1/8, 1/8T, 1/16]` with 1-beat steps at 140 BPM produces
    LFO cycle starts at the exact expected ticks over 4 beats (1, 2, 3 and 4
    cycles per beat respectively);
  - seeking into step 3 gives the same phase as continuous play;
  - the A3 detector reads the four rates per beat within ±3%.
