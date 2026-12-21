# RE-AMBER-143 — CLI render vs Studio float render, two-clip live MIDI

Queue item RE-AMBER-143 at `d2ce06531798b76ad4073acaea8b71b521c854a1`.
Result: **DIVERGENCE — PCM hashes do not match, materially.**

Construction: four tracks via `ctl.add_forge_track` with four distinct
factory presets, live MIDI notes in two regions per track, media
preserved. Studio float render via controller `export_wav_to` (Float32,
Song range); literal CLI render via integration-era `rizzdaw-cli render`
built at the same pin. Both 384000 frames at 48 kHz float32 stereo.

Comparison excluding identical silence: **all 49,196 non-silent frames
differ**. First divergence at frame 6001 (cli 1.296e-5 vs studio
7.034e-9). Peaks: cli 0.21427 vs studio 0.08630. Ratio is not a constant
gain factor (median 1.65 over sampled frames, mean dominated by sign
flips) — the two paths produce genuinely different audio, not a scaled or
dithered variant of one signal. PCM frame count and format are exact.

Evidence files: fixture + renders in warm target `/tmp/amber143-fixture/`
(cli.wav, studio.wav). Interpretation left to the integration owner:
candidate causes include divergent voice/allocation paths, different
resampling of backing media, or print-vs-live render asymmetry.
