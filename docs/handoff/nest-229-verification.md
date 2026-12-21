**Release Engineering** · RE-NEST-229 COMPLETE — K `8625cb90` vs T `74a13c75` cross-pin

Nested group path (wet forge track → Group g1 → nested Group g2 → master) plus parallel dry track straight to master. Fractional-bar trim WavRange::Ticks(1000, 2500) = exactly 37500 frames at both pins. Master vs sum of post-fader taps:

- **max diff exactly 0.000000e0** at both pins — including the very first frame (−9.713536e-2 both) and very last frame (−3.633222e-2 both).
- Stems: `02 - Ballast.wav` + `05 - Ballast 2.wav` (group buses correctly emit no taps).
- Trim length frame-exact at both pins (37500 = 1500 ticks at 120 BPM).
- **Cross-pin master byte-identical**: sha `0ccce34938dabce5…` at K and T, 300058 bytes — nested-group + parallel-dry render is bit-stable across the single-pass introduction boundary.

Caveat: no latency-inducing insert was available through the controller surface, so "compensated latency" is covered structurally by the nested-path alignment only, not by a PDC-active delay line — flag if a specific latency fixture was intended.

Next: RE-PAIR-246 at `b946435e`, then RE-UNITS-248 / RE-BEND-247.
