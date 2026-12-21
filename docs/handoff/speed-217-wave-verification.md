# RE-SPEED-217 / SPACE-208 / TIME-218 / GUARD-219 at 74a13c755

All at `74a13c755a6e95f081a236416aa33fc260d8164b`, scratch verification, branch untouched.

**SPEED-217 baseline** (11 live sources, 112 BPM, 1 bar, warm single process):
stems delivery 17924.8 ms vs mix-only 1746.0 ms; exact per-stem + mix
fingerprints recorded (persisted at /tmp/speed217-baseline.txt for the
single-pass pin comparison). All lengths exactly 51429 frames.

**SPACE-208 PASS**: forced mid-write staging failure leaves zero partial set,
zero staging residue; pre-existing export bytes exact; retry publishes clean.

**TIME-218 classification**: 390508 is CORRECT — the exact 118-applied frame
count (d=0) at 4 bars, for direct live MIDI AND real audio+prints alike;
384000 would be stale-120 behavior. Export honors the tempo change exactly.

**GUARD-219 PASS**: handwritten v1-generation drum artifact opens cold with
exact content (111/99/88), survives save/reopen unchanged; v2 factory kits
parse at this pin.
