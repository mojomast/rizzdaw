# RE-STEPS-118 — Paper Kites bar-9 saved half/full snap

Queue item RE-STEPS-118, actual-controller verification at
`c493fe2195b007b18a86783dff5132a278fa5748` (task/rune-live-integration,
warm target, scratch test never committed). Result: **PASS.**

Real import of `02-keys.mid`: the bar-9 roll pickups are exactly the three
off-grid attacks. Half snap of the earliest pickup survives save/reopen
with its exact tick value, unrelated pickups bitwise exact. Full snap of
the remaining two lands on grid and persists on grid through a second
save/reopen; the earlier half-snapped value remains exact after the second
save. Save/reopen persistence verified (not just export readback).
