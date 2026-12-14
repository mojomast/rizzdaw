# X · Effects for modern production

Read [README](README.md), [context.md](context.md) §4.1 (the wiring
checklist), [verification.md](verification.md), and the existing
[sound.md](../sound.md) and [sound-dynamics.md](../sound-dynamics.md). Names
are original. Don't name a device after a commercial product.

## X0 — Effect platform: oversampling, the CR batch, the template (Astra)

- **Oversampling:** `crates/rizz-dsp/src/oversample.rs`. 2× and 4×
  polyphase half-band up and down, reporting latency in samples. The
  stopband attenuation is ≥ 90 dB. Tests: passband ripple ≤ 0.1 dB to
  0.45·fs (original rate); stated latency matches the measured impulse
  delay; block-size invariance.
- **One CR draft for all new kinds:** Squash, Shaper, Crush, AutoFilter,
  Pump, FreqShift, Transient and Formant. The integrator lands the
  `BuiltinKind` variants once, so X1–X8 never edit `rizz-core`. Owner
  pre-approved scope.
- **Template:** `crates/rizz-dsp/src/template_effect.rs`, a minimal,
  fully tested example processor (params, create, latency, smoothing, a
  telemetry hook, tests) that Flash cards copy. Also write
  `docs/next-level/effect-template.md`, explaining each step of §4.1 with
  the template's code.
- **Telemetry:** a pattern for read-only meters (atomic values written at
  block rate), generalised from `Compressor::gain_reduction_meter`. It's
  needed by X1, X5 and X10.

## X1 — Squash: multiband upward and downward compression (Astra)

Owns `crates/rizz-dsp/src/squash.rs`.

- **Crossovers:** three bands using Linkwitz–Riley 4th-order crossovers,
  defaults 120 Hz and 2.5 kHz. The bands must sum flat (±0.1 dB) with
  processing neutral.
- **Per band:** a downward threshold and ratio, an upward threshold and
  ratio, band gain, and solo and bypass.
- **Global:** **Depth** 0–100% (scales both compression amounts together),
  Time 10–1000% (scales attack and release), input and output gain, and mix.
- **Defaults:** chosen so Depth 0% is transparent and Depth 100% gives the
  dense, upfront sound used on bass-music synths and buses. Document the
  measured curves.
- **Tests:**
  - band split and sum is flat at neutral;
  - downward compression above threshold matches the ratio in steady state
    (±0.5 dB);
  - upward compression raises a −40 dBFS tone by the specified amount;
  - crest factor on a drum loop falls ≥ 4 dB at 100% (J4);
  - telemetry reports per-band gain change;
  - no clicks on solo/bypass changes.

## X2 — Shaper (Flash)

Owns `crates/rizz-dsp/src/shaper.rs`. Copy the X0 template.

- **Curves:** Soft (tanh), Hard (clip), Fold (sine fold), Asymmetric (bias
  + soft), Rectify (full and half), and Stair (quantised).
- **Controls:** drive 0–36 dB, bias −1…1, output, mix, and oversampling
  1×/2×/4× (default 4×).
- **Tests:** each curve's transfer function at 9 input points matches the
  formula stated in the module docs (±1e-6); the J4 alias test; DC is
  removed when bias is non-zero (a one-pole HP at 10 Hz).

## X3 — Crush (Flash)

Owns `crates/rizz-dsp/src/crush.rs`.

- **Controls:** bits 1–24 (fractional, with a smooth step), rate reduction
  to 400 Hz–96 kHz by sample-and-hold, jitter 0–100% (seeded per track),
  anti-alias pre-filter on/off, and mix.
- **Tests:** 8-bit mode produces exactly 256 output levels for a full-scale
  ramp; rate reduction holds samples for the computed count; jitter is
  repeatable.

## X4 — Auto Filter (Flash, Astra review)

Depends on V2 and V4. Owns `crates/rizz-dsp/src/auto_filter.rs`.

This is the "make any audio wobble" insert.

- **Filter:** a V2 SVF or ladder, with LP/BP/HP/notch and formant
  vowel mode, cutoff, resonance and drive.
- **LFO:** V4 shapes, sync division, rate pattern (M7, when available),
  depth and phase. The LFO retriggers from the transport.
- **Envelope follower:** amount ± and attack/release, from M1 when
  available, or a local copy following the same spec.
- **Tests:**
  - a 1/8 sync at 140 BPM gives cutoff peaks every 480 ticks (exact);
  - the A3 detector reads 1/8 on pink noise through the effect (±3%);
  - block-size invariance.

## X5 — Pump: a tempo-synced volume shaper (Flash)

Depends on V4. Owns `crates/rizz-dsp/src/pump.rs`.

- **Curves:** 1/4, 1/8 and 1/2 duck shapes, plus a 16-point custom curve
  with per-point tension.
- **Controls:** depth 0–100% (down to −inf at 100%), offset (phase shift)
  and smoothing.
- **Optional trigger:** from the mix-map sidechain/duck key when present.
  Otherwise it's purely tempo-driven.
- **Telemetry:** current gain.
- **Tests:** the 1/4 preset reaches minimum gain at each beat start
  (±1 sample at 48 kHz, 120 BPM) and recovers to −0.5 dB by the stated
  release point; J4 pump depth ≥ 6 dB on a pad.

## X6 — Frequency shifter and ring modulator (Astra)

Owns `crates/rizz-dsp/src/freq_shift.rs`.

- **Hilbert-transform single-sideband shifting:** a fixed-length FIR or
  all-pass pair, chosen and justified. Shift −2…+2 kHz, plus fine.
- **Ring mode:** a sine carrier 1 Hz–5 kHz.
- Optional feedback, and mix.
- Latency reported.
- **Tests:** a 1 kHz sine shifted +100 Hz gives a 1.1 kHz peak with the
  image ≤ −50 dB; the latency report matches the measurement; stable at
  maximum feedback.

## X7 — Transient shaper (Flash)

Owns `crates/rizz-dsp/src/transient.rs`.

- The difference of fast and slow envelopes drives attack and sustain gain
  (±24 dB each), with output and mix. No lookahead, so zero latency.
- **Tests:** attack +12 dB raises the first 5 ms of a synthetic drum hit by
  ≥ 9 dB; sustain −12 dB lowers the tail at 100 ms by ≥ 9 dB; steady
  sine passes unchanged (±0.2 dB).

## X8 — Formant and comb effect (Flash)

Depends on V2. Owns `crates/rizz-dsp/src/formant.rs`.

- **Vowel morph:** A–E–I–O–U, with shift ±12 semitones and resonance.
- **Comb mode:** frequency or note, feedback ±.
- **Sync:** the vowel morph is modulatable by a synced LFO via M2.
- **Tests:** vowel formant peaks within ±5% of the table frequencies cited
  in V2; comb notches at k·f (±1%).

## X9 — Editors, chains and docs for X1–X5 (Flash, several builders)

Depends on U0. Owns device cards in `crates/rizz-ui/src/views/devices/`
(one file per device), view-models, and chains in
`crates/rizz-dsp/src/chains.rs` (a lease: one builder at a time).

- Each editor shows its telemetry: Squash band meters, the Pump curve with
  a playhead, the Shaper transfer curve, and the Auto Filter LFO/cutoff
  trace.
- **At least 12 original factory chains,** for example: "Wobble Bite"
  (Auto Filter → Shaper → Squash), "Riddim Square" (Crush → Squash),
  "Drop Glue" (Squash light → Limiter), "Pump Pad" (Pump 1/4 → Chorus),
  "Growl Throat" (Formant → Shaper → Squash), "Lo-fi Tape Crush".
- Docs: `docs/sound-bass.md`, linked from [sound.md](../sound.md).

## X10 — Gain-reduction telemetry for every dynamics device (Flash)

Depends on X0. Owns the telemetry additions in `multiband.rs`,
`limiter.rs`, `gate.rs`, `de_esser.rs` and `squash.rs`, plus mixer meter
wiring in `crates/rizz-ui/src/views/mixer/`.

Report real gain change only, never invented values. Tests: telemetry
equals the computed gain on a known signal (±0.1 dB); it reads 0 dB when
bypassed.
