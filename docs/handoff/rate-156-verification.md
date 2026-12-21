# RE-RATE-156 — retained patch and note timing through CLI --rate render

Pin `e14d8409b0120b88ada696e9ec5b97d485eac4b4`. Fixture: direct forge live-MIDI
plus audio tracks (RE-MIX-154 fixture), CLI renders `--range 2` at
`--rate 44100` vs `--rate 48000`. **PASS** within scope.

- Duration exact at both rates: 176400 frames @ 44.1k = 192000 frames @ 48k = 4.000 s.
- Patch retained: peak 0.2230 (44.1k) vs 0.2227 (48k), non-silent synth output both.
- Note/audio timing retained: 10 ms-resolution energy envelope reaches its maximum
  at 0.33 s at both rates — no rate-dependent drift.

Scope caveat: the fixture's timing content is dominated by the audio clip at 0;
the envelope comparison is 10 ms-resolution. Studio-side 44.1k comparison not
rerun here — CLI/Studio PCM parity at 48k is already proven byte-identical in
RE-AMBER-153 at this same pin.
