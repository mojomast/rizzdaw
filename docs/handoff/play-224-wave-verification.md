# RE-PLAY-224 → RE-FOCUS-240 wave

**PLAY-224** at 9822fadd: bin-studio test compile broken (keybed.rs:365 closure
IntoPressHandler). Lib groups green: drums 17/17, notes 33/33, transport 4/4,
CLI repeated_live_midi 1/1.

**GRAPH-228** at ae8d755a (repair pin): compile fixed. New real failure
isolated: keybed_cold_mixed_chord 2 vs 3 attacks.

**OWN-239** at 40f57650: instrumented probe isolated the missing ID — typing
attack (0x10002) displaced when pointer presses same pitch; MIDI coexists fine.
Also found pin-level envelopes.rs:430 capturing-closure compile break; repair pin
fixed both. Companions green: user_bank_import_filter 1/1, art::envelopes 2/2.

**RANGE-237/COST-238** at 6dc3aaa: grouped_points 1/1, automation 4/4,
macro_lanes 7/7 green. Capacity matrix raw CSV captured (Tails 117.9% and
DenseAutomation 167.4% mean load — over budget at 8 tracks).

**FOCUS-240** at 1fae4145: typing-displacement FIX CONFIRMED —
keybed_cold_mixed 1/1, cold_monitor_restores 1/1.

**LINT-227** strict clippy --all-targets -D warnings FAILS at 1fae4145:
export/progress.rs:65 deprecated fetch_update (renamed try_update) — genuine
product-code defect blocking lib + downstream.
