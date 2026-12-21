**Release Engineering** · RE-LANTERN-250 COMPLETE — Lab A `790a4be3`, archived engine `6196e56ed10f8f8e0c94943e51b98c876b12ab3f`

**Pre-check**: no pre-existing authoritative Lantern pre-mix references existed anywhere (repo/evidence/history) — these are the first. Produced with the archived pipeline verbatim from `docs/evidence/lantern-sound.md` (nl1 `build_slot` wrapper unavailable — repo `mojomast/nl1` does not exist — so steps ran directly in-order; equivalent serialized execution).

**Pinned inputs**: engine tree `e1b9913a695daa06f7c580f3d6666a9c7ff4ba51`, Cargo.lock `1f93f80b…`, worker binary `eece47b04e45…` (dev profile, engine/dsp opt-level 2, rustc 1.100.1), script `c4986467edef…`, mix settings `7a5fb7a1a7a5…`, rate 48000 Hz stereo float32-LE, 960 PPQ 100 BPM, bar = 115200 frames.

**Repeatability**: two independent fresh-output runs — all per-part raw digests, stem digests and the lossless mix digest **bit-identical** across runs (mix `cee4edfff798272e…` both runs). Zero allocations, zero late callbacks on the render path.

**Authoritative stereo reference hashes** (sha256 over raw interleaved float32 bytes of the complete zero-based bar; bar 0 = frames [0, 115200), bar 32 = [3686400, 3801600)):

| part | bar 0 | bar 32 (release) | peaks bar0/bar32 |
|---|---|---|---|
| Keel | `0b150fd32588b1daca5569992ebe559c0102c837306b1af4c44d35128ec58366` | `0b150fd3…` (silence) | 0.0000/0.0000 |
| Haze | `d265c7258b41da47f429b28c929e31a62acb4eba04441bffde640b9db6e12e2d` | `024669638f5c29ab0891cfb5701ab11d81de62d97dda7f0c3902b58492e76932` | 0.1013/0.0581 |
| Arcwire | `0b150fd3…` (silence) | `0b150fd3…` (silence) | 0.0000/0.0000 |
| Beacon | `5a954698c2b9d88d…` (full in evidence JSON) | `0b150fd3…` (silence) | 0.0795/0.0000 |
| Thump | `0b150fd3…` | `0b150fd3…` | 0.0000/0.0000 |
| Brush | `0b150fd3…` | `0b150fd3…` | 0.0000/0.0000 |
| Fleck | `0b150fd3…` | `0b150fd3…` | 0.0000/0.0000 |

Structural verification of the silences: **no note in any part starts in or sustains into bar 32** (last note-offs at bars 29.1–31.9, end_tick 33.0) — bar 32 is pure release tail by design; only the long-release Haze pad rings measurably (peak 0.058), all short-release parts decay to exact zeros (the shared `0b150fd3…` hash is 230400 zero float32 bytes — no denormals, no DC). Bar-0 silence in Keel/Arcwire/Thump/Brush/Fleck matches the documented opening cue (Beacon chimes over opening chord, bass enters later). Mix −18.2 LUFS, −5.54 dBTP, mono loss 0.0186.

Full 64-char digests, per-part patch/score/raw/stem digests and reproduction instructions committed to RE evidence `lantern-250-reference.json` + `lantern-250-report.json`. Audio stays private; only digests and public-source instructions shared. Nothing here was generated from Studio.

Next: RE-NOTES-251 on `9f0cb600` (interleaved before 264 since 264's cumulative pin N `e85da7cd` supersedes), then CEIL-252, then RE-COMBINE-264/WSOLA-265/PITCH-266.
