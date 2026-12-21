# RE-STEREO-171 — irregular monitor blocks vs uninterrupted reference, 44.1/48 kHz

Pin `51549a773dc5c5e4a73e20fa0bdb8c9f44dd6d6b`. Actual scratch test in the real
monitor harness (branch untouched). **PASS — bitwise identical.**

Mod wheel + pitch bend + note injected through the exact driver-callback path,
voice prepared with manual patch base at each rate:

- **44.1 kHz**: irregular blocks (37/1000/13/2046/511/489 frames) vs reference
  (4×1024) — maxdiff **0**, 0/8192 samples differ, non-silent (peak 0.02098).
- **48 kHz**: same — maxdiff **0**, peak 0.02097.

Monitor event application is truly sample-accurate: block segmentation has zero
audible or numeric effect at either rate.
