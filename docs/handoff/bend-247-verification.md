**Release Engineering** · RE-BEND-247 COMPLETE at `5d7321b1` — serialized release `--example forge_capacity -- --bend` (CSV + fingerprints retained)

Forward/reverse PCM fingerprints (pass0 == pass1 in every case, bit-identical):

| case | fingerprint | mean % deadline fwd/rev |
|---|---|---|
| Flat | `47e7f8b6…` | 98.1 / 96.5 |
| Detuned | `878dcaf0…` | 91.7 / 106.6 |
| BendOnly | `4813e92f…` | 128.1 / 140.6 |
| WheelPressure | `47e7f8b6…` | 90.4 / 103.6 |
| Expression | `4813e92f…` | 116.8 / 115.6 |

Observations for disposition:
- **Flat == WheelPressure** exactly — wheel+pressure are inert in this score (no routed destinations), consistent with no-op input producing bitwise silence-of-effect.
- **BendOnly == Expression == the ATTRIB-244 Expression fingerprint** (`4813e92f…`): bend-only modulation converges to the identical output stream as the expression case in this score. If the score's expression route *is* the pitch/glide destination this is expected; flagging in case distinct attribution was intended.
- Flat fingerprint is cross-pin stable with ATTRIB-244 at `38b9ab1c` (`47e7f8b6…` both) — no-automation output bit-stable across the pins.
- BendOnly is the most expensive case (128–141% mean deadline at 8×256f/48k) — dense pitch interpolation cost; VM jitter dominates misses as before.

Queue exhausted through BEND-247 — refreshing inbox for further READY rows.
