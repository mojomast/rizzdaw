# RE-LIFT-66 — prism/prism-lift real-loader recall

Queue item RE-LIFT-66 (input O + Plugin `22bf75838`, destination Plugin
and QA). Result: **PASS 15/15** — `docs/handoff/check_prism_lift_recall.py`;
evidence with full harness output in `docs/evidence/prism-lift-recall.json`.

Method: real consumer build — `crates/rizz-engine/examples/lift_load.rs`
compiled at exact Plugin pin `22bf75838e2dc08783460e7187386d930b88085a`
(worktree /tmp/pinP, binary `/tmp/pinP/target/debug/examples/lift_load`),
loading `lab/prism.patch.json` and `lab/prism-lift.patch.json` extracted
byte-exactly from `8dfa64becb4b65a5ab81d770f275d03ff6f7ae93` through the
real `forge_patch::RecipeBanks::bind` loader.

Exact command:
`/tmp/pinP/target/debug/examples/lift_load /tmp/lift/prism.patch.json /tmp/lift/prism-lift.patch.json`

Findings:

- both patches bind cleanly through the real loader — zero errors
- oscillator base survives recall exactly: osc1 pos 0.28, level 0.39
  (prism) / 0.515 (prism-lift); osc2 detune expands canonically
  (wire 0.065 → 6.5 cents)
- all seven via=velocity routes retain via through recall; depths exact
  including negative −0.25 and velocity-via-velocity self-modulation 0.125
  in prism-lift
- observed: route slots compact in recall (saved slots 1–5 → dense 0–4);
  internally consistent, noted for Plugin disposition
