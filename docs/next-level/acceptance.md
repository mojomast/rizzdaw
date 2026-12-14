# Acceptance journeys

Each journey has a **human** form (a musician at the desktop) and, where it
makes sense, an **automated** form that a test or the agent eval harness (A6)
runs. Numbers here are the targets. Tests assert them as written, and
nobody changes them to fit an implementation.

The A-lane descriptors are defined in [a-agent.md](a-agent.md#a1--listen-design-astra).
In short: the band envelope is the RMS of the 200–2,000 Hz band at a 200 Hz
frame rate, and the wobble rate is the dominant period of that envelope,
mapped to a musical division at the project tempo.

## J1 · Wobble out of the box (NL1)

**Human:** in a new project at 140 BPM:
1. Add a Forge track and pick **Bass → Wobble 1/8T** (or any preset tagged
   `wobble`).
2. Hold C1 for two bars.
3. Change the tempo to 150 BPM and hold C1 again.
4. Turn the **Wobble Rate** macro through its steps.
5. Record a two-bar **rate pattern**: 1/4, 1/8, 1/8T, 1/16.

**Pass if:**
- the wobble is audibly locked to the beat at both tempos;
- the macro steps change rate exactly on the beat grid;
- the pattern plays back identically after save and reopen.

**Automated** (`crates/rizz-engine/tests/forge_wobble.rs` plus a CLI probe):
- Render C1 for 8 bars at 140 and at 150 BPM. The detected wobble rate is
  within ±2% of 1/8T at both tempos.
- Peak-to-trough band-envelope depth is ≥ 12 dB.
- No clipping, and the sample peak is ≤ −0.3 dBFS with the preset's default
  output.
- The render is bit-identical at block sizes 64, 256, 480, 512 and 4096, and
  between a full render and a range render of bars 3–6 (cut from the full
  render).
- The allocation guard is clean for 8 bars of 16-voice unison playback.

## J2 · Dubstep drop from a style (NL1)

**Human:** choose **New from style → Dubstep**. A 64-bar skeleton opens with
these sections: intro 16, build 8, drop 16, break 8, build 8, drop 8. It has
half-time drums, a sub, a wobble bass, a riser and a mix with the bass
ducked by the kick. Press play.

**Pass if:** it sounds like the genre without any edits, and every part is
editable: patterns, Forge patches, modulators, mix.

**Automated** (`rizzdaw-cli style dubstep --out <dir>` then `listen`). Across
the drop bars:
- tempo detected at 140 ± 0.5 BPM;
- snare onset on beat 3 (half-time) in ≥ 90% of bars;
- wobble detected in ≥ 75% of bass bars, at the rates the pattern programs,
  within ±3%;
- sub (< 120 Hz) stereo correlation ≥ 0.95;
- the bass band dips ≥ 3 dB within 60 ms of each kick (sidechain);
- integrated loudness −9 ± 2 LUFS;
- true peak ≤ −1.0 dBTP (labelled as an estimate per mastering.md);
- zero clipped samples.

## J3 · An agent makes it wobble (NL1)

**Automated** (A6 eval harness, plus the README procedure for humans). A
fresh agent session gets only:
- the `actions` catalog;
- [agent-guide.md](../agent-guide.md);
- the prompt *"Make a 32-bar dubstep drop at 140 BPM with a proper
  wobble bass that changes rate, a sub, half-time drums and sidechain."*

It may call `plan`, `apply`, `render`, `listen` and `critique` any number
of times within 40 tool calls.

**Pass if:**
- the final project meets the J2 drop criteria;
- `critique` reports no "missing" findings;
- it does so in ≥ 4 of 5 runs with **DeepSeek Flash as the agent model**
  (the weak-agent bar), and in 5 of 5 with Astra.

Store transcripts and metrics as evidence. This journey is what "achievable
easily out of the box" means.

## J4 · Make it pump, make it scream (NL2)

**Human, three steps:**
1. On a pad, add **Pump** (1/4 preset).
2. On a lead, add **Squash** at depth 60%.
3. On a drum bus, add **Shaper → Fold**.

**Pass if:** each change is audible, reversible with undo, and each device
shows live metering where it measures something.

**Automated:**
- Pump: pad band-envelope dips are ≥ 6 dB at quarter-note positions.
- Squash: crest factor falls ≥ 4 dB on a drum loop at depth 100%, and
  quiet passages rise ≥ 6 dB.
- Shaper: Fold raises 3rd–7th harmonic energy on a sine.
- Each device has an oversampling alias test: a sine sweep to 18 kHz at
  48 kHz with aliased energy ≤ −70 dBFS.

## J5 · Write music faster (NL2)

**Human:**
1. Set the project key to F minor and turn on scale lock in the piano roll.
2. Stamp i–VI–III–VII with the chord tool.
3. Add an Arp MIDI effect to a hosted VST3 instrument.
4. Draw an 808 line with two slide notes.
5. Open the step sequencer and add accents.

**Pass if:**
- notes outside the key can't be placed while lock is on;
- chords land on the correct degrees;
- the hosted instrument plays the arpeggio;
- the slides glide audibly on Forge;
- everything survives save and reopen.

**Automated:** a unit test per feature, plus a journey test in
`tests/journeys` for scale lock plus chord stamp plus slide notes.

## J6 · Time (NL3)

**Human:** a 4/4 project at 140 BPM. Insert a bar of 7/8 at bar 17 and ramp
the tempo to 150 over bars 25–33. Launch three clips from the launcher grid
and capture them to the arrangement.

**Pass if:**
- the grid, metronome, automation, synced LFOs and delay times all follow
  the map;
- old projects open unchanged;
- the captured arrangement matches what was launched.

**Automated:** a tempo-map migration over every example project, with
identical renders for projects without changes. Ramp tests compare the
sample positions of beat onsets against the analytic integral of the tempo
curve, within ±1 frame.

## Guardrails that hold at every milestone

- Afterglow's render hash is unchanged:
  `90629d6cf3f8682c27274705f4c2d896eb5d26df45f05e369c6f42494844d6af`.
  The only exception is the owner-approved Q8 re-baseline, which replaces
  this hash and the PCM references below in a single recorded commit.
- The showcase and factory PCM references are unchanged on Linux.
  `tools/check-renders.py` and `generate.py --check --render` must pass.
- The 0.8.3 parity fixtures (`tools/render-parity.py`) are unchanged.
- R-PERF-01 offline throughput stays ≥ 8×, and a new Forge-heavy fixture
  (V13) has its own budget.
- Every new RT path runs under the allocation guard.
