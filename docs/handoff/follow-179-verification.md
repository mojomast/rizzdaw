# RE-FOLLOW-179 — callback follows automation, frozen at stopped cursor

Pin `4c1d050a76a08bca4e03428b2360dd45c28ac182` tree `de63df02fa98336ca4f8f90acd178427caf28569`.
**PASS — all six dispatched serial groups green, plus scratch comparison:**

- engine::position_tests 4/4, forge_studio:: 14/14, forge_node:: 29/29,
  controller::monitor:: 9/9, typing:: 1/1, midiin:: 7/7.

Scratch comparison vs prior CLOCK-172 (macro lane ramp 0→1 over two bars,
manual macro base 0.9, held note, 10240 frames):

| monitor | peak | interpretation |
|---|---|---|
| frozen @start (lane 0.0) | 0.0226 | lane value at cursor applied |
| frozen @end (lane 1.0) | 0.1043 | cursor position material: maxdiff vs start 1.15e-1 |
| rolling 0..frames | 0.0262 | differs from frozen endpoints (maxdiff 1.15e-1) — ramps through intermediates |
| manual-only `prepare_for_track` (CLOCK-172 path) | 0.1003 | lanes stripped: differs from frozen@end 7.6e-2, frozen@start 1.15e-1 |

Divergence scope (superseding CLOCK-172): with `prepare_following` the monitor
now applies rack macro automation — frozen exactly at the stopped cursor when
transport is negative, following arrangement positions when rolling. The
non-following path still strips lanes (CLOCK-172 behavior unchanged).
