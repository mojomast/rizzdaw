# RE-KEYS-35 — typed display round-trips

Queue item RE-KEYS-35 (input O+H, destination Plugin). Result: **PASS 14/14**
— `docs/handoff/check_typed_display_roundtrip.py`; vectors in
`docs/evidence/typed-display-roundtrip.json`.

Findings at pin H (accepted unit matrix):

- Hz/kHz cutover: 999.9 Hz displays in Hz, exactly 1000 displays
  `1.000 kHz`; ms/s cutover: 0.9999s in ms, 1.0s in seconds. The boundary is
  unit-cosmetic only: typed `1000 ms` and `1 s` normalize identically.
- **normalized precision and display stability are separate domains**:
  typed `1.0004 kHz` holds its exact wire position while redisplaying the
  rounded `1.000 kHz` — wire precision survives display rounding; display
  is a pure deterministic function of position.
- half steps: 100 cents = normalized 1.0 exactly; typed half-cent precision
  exact; one coarse step = 1 cent (1% normalized span), fine = 0.1 cents;
  stepped displays remain distinct at 2-decimal readout.
