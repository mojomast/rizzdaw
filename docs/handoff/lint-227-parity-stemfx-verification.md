# RE-LINT-227 closeout + independent parity/STEMFX probes

**LINT-227 GREEN** at `3a452530d5156897fd35fd58c1068b24e546de14` tree
`0a101d9e3c6cbb0eeffe058cb1f1c4a9b0d02d63` (exact): strict
`cargo clippy --all-targets -- -D warnings` — zero errors across lib, bin,
all test targets. forge:: runtime group 75/75 green (1 ignored).
Campaign path: lib fetch_update deprecation (ace2a1b8) → 7 bin lints
(a57f28f9) → final unused-mut test delta (3a452530) → clean.

**Studio/CLI render parity** (priority-7 probe): bitwise identical overlap
(max diff exactly 0.000e0) on mixed MIDI/drum/pan project.

**STEMFX probe** (priority-2): send hygiene exact — keys stem bitwise
identical with and without the echo send (max diff 0.000e0): sends never
bleed into source stems. Caveat: echo bus contribution barely moved master
energy (wet/dry 1.003 at -6 dB with drum-dominant content) — echo presence
assertion weak in this fixture; stem hygiene is the strong result.
