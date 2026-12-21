# RE-SIDE-146 / DRUM-150 / CHOOSE-148 — round 3 remainder

Pin `f72f0b13ed5d472999f64e55122a29a51b649857`.

**RE-SIDE-146 PASS** — actual-controller render comparison: solo-A export
is byte-identical to the muted-B export — sidechain/solo isolation exact,
no leak of B or its ducking contribution into the solo render; the full
mix differs from both as expected.

**RE-DRUM-150 partial** — the pin's own drum controller suite passes 6/6
at this pin. A consecutive-clip variation construction needs drum-clip
creation outside the public controller surface (existing tests drive
fixtures built on raw document JSON); the custom comparison is an
admission boundary this round, honestly reported.

**RE-CHOOSE-148 BLOCKED-adjacent** — verification requires the studio
Runtime harness, which is red at this pin for forge-dependent fixtures
(missing Forge print root reported in RE-DOCK-152 receipt); chooser
paths that don't need a forge print may still be verifiable once the
integration owner repairs the harness. Not claimed.
