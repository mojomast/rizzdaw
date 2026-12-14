# V · Forge, a native stateful synthesizer

Read [README](README.md), [context.md](context.md) §1–2 and §4,
[verification.md](verification.md), and SPEC §4.1, R-RT-*, R-ENG-*. Forge is a
**new** instrument. Inspire keeps its stateless voice and must stay
bit-exact.

**The target sound:** a resonant, swept, driven filter on rich wavetables,
moved by tempo-locked LFOs whose rate changes on the beat; mono legato with
glide for basses; and unison stacks for leads. This is a sound-design
synthesizer built for bass music, and good for everything else too.

**Shared code locations** (V0 settles the final names in its design note):

| Path | Contents | Used by |
|---|---|---|
| `crates/rizz-dsp/src/forge/` | Oscillators, voice, matrix, params, patch | V lane |
| `crates/rizz-dsp/src/zdf/` | Topology-preserving filters: SVF, ladder, comb, formant | V2, X4, X8 |
| `crates/rizz-dsp/src/motion/` | Tempo-aware LFOs, divisions, rate patterns, step/random/follower modulators | V4, M1, M7, X4, X5 |

## V0 — Forge architecture, CR and interfaces (Astra)

**Settle these decisions and record them in `docs/forge-design.md`.**

1. **Placement.** Recommended: Forge is a **native instrument processor on
   the track**. It's fed by the event compiler in
   `crates/rizz-engine/src/instrument.rs`, the same sorted edges and chase
   lanes hosted instruments receive, and its patch is device state. The
   alternative, a per-clip tone like Inspire, can't support per-track
   automation, modulators or macros. Write a CR draft for whatever core
   change is needed: an instrument-device variant, or a track instrument
   slot. This is owner pre-approved scope.
2. **Seek, loop and range semantics.** Forge voices are stateful (filters,
   envelopes, glide). The requirements:
   - (a) an offline range render equals the matching slice of the full
     render, by deterministic pre-roll from the earliest sounding note-on,
     with a stated maximum chase window;
   - (b) live seeks and loop wraps never compute an unbounded fast-forward
     on the audio thread. Decide between precomputing chase state off-thread
     at plan install, starting chased voices at a documented
     reduced-fidelity state, or both.
   
   State the audible difference, if any, and test it.
3. **The parameter registry.** Every Forge parameter gets a stable key
   (`osc1.pos`, `filter1.cutoff`, `lfo2.rate`, `lfo2.sync`, `matrix.3.depth`, …),
   unit, range, taper, default, smoothing time and help text. This table is
   what V9 wires into automation, macros, modulators, CLI, MCP and help
   (U3). Keys never change once released.
4. **Patch format.** A versioned, bounded JSON schema
   (`docs/schema/forge-patch.schema.json`) with validation that rejects
   unknown fields. Factory preset names are durable IDs, as in Inspire.
5. **Capacity and budgets.** Initial targets, to calibrate in V13:
   - up to 32 voices, up to 16 unison per oscillator, 2 wavetable
     oscillators plus sub and noise, 2 filters (serial or parallel),
     3 envelopes, 4 LFOs and a 16-slot matrix;
   - a "Wobble 1/8T" patch holding 4 notes must render ≥ 40× real time
     offline (release, Linux reference) and use ≤ 5% of one core at 48 kHz.
6. **Determinism:** oscillator start phase and random sources come from
   note-on tick and key, never from time or an OS RNG.
7. **Compatibility for older readers.** Recommended: Forge MIDI clips keep
   printing the existing backing WAV, the way Inspire clips do, so older
   builds play audio instead of silence.
8. **Dependencies:** ask the integrator to add the workspace's existing
   `rustfft` to `rizz-dsp` for building tables (V1).

**Deliverables:**
- module skeletons with public traits and **red tests** for V1–V5, written
  so Flash cards can fill in bodies;
- `motion/division.rs`: the musical-division type (1/1 … 1/64 with dotted
  and triplet), converting division plus tempo to ticks and frames, with
  tests. Everyone depends on it;
- the CR draft;
- `docs/forge-design.md`.

**Acceptance:** an Astra reviewer signs off the design. Downstream packets
reference real type names, and the red tests compile and fail.

## V1 — Wavetable oscillator core (Astra)

Owns `crates/rizz-dsp/src/forge/osc.rs` and `forge/tables.rs`.

- **Tables:**
  - 2,048-sample single cycles, up to 256 frames per table;
  - band-limited mip levels per octave, built off the audio thread from a
    harmonic or frame recipe via FFT, then zeroing bins above each level's
    Nyquist, then an inverse FFT;
  - built tables are cached immutably (an `Arc`), never on the RT thread.
- **Playback:**
  - interpolated frame position (`pos`, 0–1) with per-sample modulation;
  - mip level chosen per block from pitch, with crossfading between
    adjacent levels to avoid switching clicks;
  - linear or cubic sample interpolation (justify the choice).
- **Warp modes:** none, bend (phase distortion), sync (hard-sync to a
  virtual master ratio 1–8), mirror, and pulse-width
  (`warp.mode`, `warp.amount`).
- **Unison:** 1–16 voices, detune 0–100 cents with a curve, stereo spread
  0–100%, blend between the centre and side voices, and phase randomisation
  seeded from note-on.
- **Tests:**
  - **alias test:** a saw table swept from 100 Hz to 10 kHz at 48 kHz has
    aliased components ≤ −80 dB relative to the fundamental;
  - frame-position continuity;
  - unison sum level within ±1 dB across 1–16 voices at the default blend;
  - an allocation-guard test.

## V2 — Zero-delay-feedback filters (Astra)

Owns `crates/rizz-dsp/src/zdf/`.

Topology-preserving (trapezoidal) designs:
- a state-variable filter with LP, BP, HP, notch and peak outputs at
  12 dB/oct, and a cascaded 24 dB/oct option;
- a 4-pole ladder low-pass with resonance up to self-oscillation and a
  saturating feedback path;
- a comb filter (positive and negative feedback, 20 Hz–5 kHz);
- a **formant** filter: a vowel morph A–E–I–O–U built from parallel
  band-passes, with formant frequencies from public phonetics tables, cited.

Requirements:
- stable under per-sample cutoff and resonance modulation across
  20 Hz–20 kHz at 44.1–192 kHz;
- `drive` pre-gain into the nonlinearity;
- denormal flushing.

Tests:
- frequency response against the analytic prototype at the cutoff (±0.5 dB
  for SVF LP/HP);
- a resonance peak test;
- a hard-modulation stress test (cutoff jumping 20 Hz ↔ 18 kHz every
  sample) with no NaN/Inf and bounded output;
- a self-oscillation pitch test (±10 cents);
- block-size invariance.

## V3 — Envelopes (Flash)

Owns `crates/rizz-dsp/src/forge/env.rs`. Follow the V0 interface.

- ADSR with separate attack/decay/release curve controls (−100 to +100,
  from log through linear to exponential);
- attack 0–10 s, decay 1 ms–20 s, sustain 0–100%, release 1 ms–20 s;
- retrigger modes: `restart`, `legato` (continue from the current level)
  and `reset-to-zero`;
- envelope output is sample-accurate at gate edges.

Tests use the spec numbers above:
- linear attack reaches 50% at half the attack time (±1 sample);
- legato retrigger doesn't drop below the current level;
- release from a non-sustain level takes the configured time to −60 dB
  (±1%).

## V4 — Tempo-aware LFO library (Flash, Astra review)

Owns `crates/rizz-dsp/src/motion/lfo.rs`. Uses `motion/division.rs` from V0.

- **Shapes:** sine, triangle, saw up, saw down, square, pulse (width), sample
  & hold, smooth random, and a user step table of 2–32 steps with per-step
  glide.
- **Rate:** free (0.01–40 Hz) or **synced** to a division, plus a ×0.5–×2
  fine multiplier.
- **Phase:** start phase 0–360°.
- **Retrigger:** `transport` (phase from project ticks, the default for
  synced), `note` (phase from note-on), or `free` (phase from the voice's
  start, for unsynced only).
- **Shaping:** delay 0–4 bars and fade-in 0–4 bars, both in musical time
  when synced; unipolar or bipolar output.
- **Pure function:** the LFO is a pure function of (tick position, tempo,
  note-on tick, params). That makes it deterministic across seeks, loops
  and block sizes.

Tests:
- a 1/8T LFO at 140 BPM has period 1/3 beat (exactly 320 ticks);
- the phase at tick T equals the phase after seeking to T;
- a square wave transitions exactly on the grid;
- the S&H sequence is repeatable for the same note-on tick.

## V5 — Modulation matrix and voice manager (Astra)

Owns `forge/matrix.rs` and `forge/voice.rs`.

- **Matrix:** 16 slots of source → destination × depth (bipolar), each with
  an optional **via** source that scales depth (e.g. mod wheel × LFO).
- **Sources:**
  - LFO1–4, ENV1–3 (ENV1 is the amp envelope);
  - velocity, key (centre C3), note-on random (seeded);
  - mod wheel, pitch bend, aftertouch (from instrument events when present);
  - macros M1–M8;
  - a constant.
- **Destinations:** every continuous registry parameter, including **LFO
  rates and depths of other slots**.
- **Evaluation:** per-voice sources evaluate per voice. Global LFOs (a
  per-LFO option) share phase across voices. Modulation sums in
  normalized parameter space, then maps through the parameter's taper.
- **Voices:**
  - polyphony 1–32;
  - **mono** and **legato** modes with glide 0–2 s, `always` or `legato
    only`, and constant-time or constant-rate glide;
  - voice stealing: oldest released first, then quietest;
  - the unison stack is per voice.
- **Tests:**
  - 16-slot routing of LFO→cutoff equals manual modulation;
  - legato with glide reaches the target pitch in the glide time (±1 ms);
  - stealing doesn't click (a ≥ 1 ms fade);
  - the allocation guard holds at 32 voices × 16 unison.

## V6 — Oscillator extras: FM, ring, sync, sub, noise (Flash, Astra review)

Owns `forge/osc_extras.rs`. Builds on the V1 interfaces.

- linear FM from osc 2 → osc 1, index 0–10, through-zero optional;
- ring modulation amount;
- a sub oscillator (sine, triangle or square, −1/−2 octaves) and a noise
  generator (white, pink, crackle) with a filter routing switch;
- the FM path uses a band-limited sine, with an alias test like V1 at
  index 3.

## V7 — Post-voice effects slots (Flash)

Owns `forge/fx.rs`. Forge carries an internal serial chain of up to four
**existing** rizz-dsp processors: Distortion, Saturation, Chorus, Delay,
Reverb, Equalizer, Compressor, plus X-lane devices once they exist. They're
built at plan time through the same `create()` registry as track effects.
Their parameters join the Forge registry under `fx.<n>.<key>`. Tests:
bypassed slots are bit-identical to no slots, and the allocation guard holds.

## V8 — Engine integration (Astra)

Owns new `crates/rizz-engine/src/forge_node.rs` and its tests. The
integrator wires `plan.rs`, `render.rs` and the module roots.

- Feed Forge from the instrument edge compiler, so native MIDI clips on a
  Forge track play live.
- Implement the V0 seek and chase policy.
- **Freeze and print** reuse the existing paths for hosted instruments.
- Delay compensation reports any oversampling latency.

Tests:
- block-size invariance;
- range render equals the full-render slice (J1);
- loop wrap at bar 8 → 1 is continuous for a transport-synced LFO;
- plan swap mid-note keeps the voices sounding;
- the allocation guard;
- old projects' renders are unchanged.

## V9 — Registry to automation, macros, CLI and persistence (Flash)

Owns `forge/params.rs` (wiring only), `apps/rizzdaw-cli/src/agent/edit/forge.rs`
and the tests. The integrator wires the catalog.

- Expose Forge parameters to effect automation, as `forge.<key>` targets,
  and to rack macro mapping.
- Add a CLI `forge` op:
  `{"op":"forge","track":"Bass","preset":"Wobble 1/8T","set":{"filter1.cutoff":0.35,"lfo1.sync":"1/8T"},"route":[{"slot":2,"source":"lfo1","dest":"filter1.cutoff","depth":0.6}]}`.
- Validation errors carry the field path.
- Tests: patch round trip through save and reopen; every registry key
  settable from the CLI; unknown keys rejected; plan/apply/reopen.

## V10 — Forge editor essentials (Flash)

Owns `crates/rizz-ui/src/views/forge/` and a framework-free view-model per
U0. Pages:
- **Simple:** preset browser, 8 macros, a waveform scope, and the Wobble
  Rate/Depth/Grit/Vowel macros when the preset maps them.
- **Oscillators:** table picker and frame display, position, warp, unison.
- **Filter:** type, a curve display, cutoff, resonance, drive.
- **Mod:** LFO shape editor with sync division menu, envelopes, and a
  matrix list.

Every control gets its tooltip and accessible label from the registry help
text. Tests: view-model unit tests for each page, plus one snapshot per
page at 1280×720.

## V11 — Original wavetable recipes (Flash)

Owns `crates/rizz-dsp/src/forge/recipes.rs`, with tests. Write at least 48
table recipes as **code**: harmonic amplitude/phase functions of frame
index, or short formulas. No committed binary tables. Families:
- **Basic:** sine → saw → square morphs.
- **Vowel:** formant-weighted harmonics A→E→I→O→U.
- **Growl:** odd/even harmonic sweeps with comb notches.
- **Metal:** inharmonic-ish spectral spikes kept periodic.
- **Digital:** bit-reduced spectra.
- **Organ/drawbar:** stepped registrations.
- **Reese:** detune-friendly saw stacks.
- **Noise-band.**

Every recipe has an original name and a one-line description. Tests: tables
build under 50 ms each (release), and no recipe produces DC or NaN.

## V12 — Factory presets (Flash; several Flash builders by bank)

Owns `crates/rizz-dsp/src/forge/presets/` (JSON or Rust data) and a preset
validator test. Make at least 128 original presets across these banks:
- **Wobble (24):** 1/4, 1/8, 1/8T, 1/16, rate-pattern, vowel wobble,
  growl, riddim square, talking.
- **Bass (24):** sub, reese, 808 glide, neuro, FM, pluck bass.
- **Lead (16).**
- **Pad (16).**
- **Pluck/Keys (16).**
- **Supersaw (8).**
- **FX/Riser/Impact (12).**
- **Arp/Sequence (12).**

**Every Wobble and Bass preset maps macros M1–M4** to Wobble Rate (a
discrete division sweep), Wobble Depth, Grit (drive + Shaper/X2 when
available) and Vowel/Table position. Add tags for genre, character and
key range.

**Tests:** each preset renders C1, C3 and C5 for one bar with
non-silent output, no clipping at the default level, and — for Wobble —
the A3 detector finds the stated rate (±3%).

## V13 — Performance pass and Forge fixture (Astra)

Owns a `benches/perf` extension (via the integrator) and Forge hot-path
optimisation.

- Add a Forge-heavy R-PERF fixture: 8 Forge tracks with wobble and supersaw
  patches, 4–8 notes each, plus X-lane effects.
- Profile before optimising. Then make the hot paths SIMD-friendly, with
  structure-of-arrays unison and block-rate modulation where inaudible
  (≤ 32 samples).
- Keep the determinism and alias tests green.
- Record budgets in the evidence: offline × real time, % of one core at
  48 kHz / 480 frames.
