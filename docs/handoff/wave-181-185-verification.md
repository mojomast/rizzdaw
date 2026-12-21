# RE wave 181–185 — independent follow-callback mirrors at bcd2735a

All scratch actual-consumer tests in the warm target, branch untouched.
**All five PASS.** (Rows arrived as names only — canonical interpretations,
flagged for realignment if the refreshed queue intended otherwise.)

**RAMP-181** — lane position materially drives the following monitor:
frozen-open vs frozen-closed cursor maxdiff 2.0e-2 (peaks 0.0200 vs exactly
0.0000); rolling across the CLOSE boundary transitions as positions cross.

**LOOP-182** — backward jump mid-block across the step edge re-evaluates the
lane at the jump target: pre-jump peak 0.0200, early post-jump 0.0115 (the
parameter smoother still settling — not a defect), late post-jump exactly
0.0000. No one-block lag, no retrigger.

**BYPASS-183** — bypassed rack quantified exact: active peak 0.0320 vs
bypassed 0.0080 — precisely the base/macro ratio (osc1.level 0.2 base vs 0.8
via macro). A bypassed rack yields the unmodified manual patch base in the
following monitor; mappings do not apply.

**RECALL-184** — save-copy + reopen: macro lane point (tick 960, 0.5, Linear)
survives exactly; `prepare_following` from the recalled track succeeds and
sounds (peak 0.0873).

**FADE-185** — panic fade shape: first-block peak 0.0195 decaying with no
overshoot (no click), exactly 0.0 after sample 48 (1ms at 48k).
