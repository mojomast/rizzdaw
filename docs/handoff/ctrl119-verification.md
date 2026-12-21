# RE-CTRL-119 — host-neutral release and sustain fixtures

Queue item RE-CTRL-119. Verification vehicle: the `forge_capacity` harness
itself is host-neutral — pure offline adapter path, no host, and it
enforces the release/sustain contract internally per block:

- idle case must produce pure silence (`idle signal` rejected)
- sustained case must hold exactly 4 deferred lanes (`lost sustain`)
- pedal lift must be accepted and must clear every sustained lane
  (`stuck pedal` rejected)
- zero dropped adapter events, zero invalid DSP samples, finite output

Host-neutrality comparison: running the harness across block sizes
64/128/256/512 — identical pass/fail across the sweep demonstrates the
release/sustain behavior is independent of host block sizing (the harness
schedules identical absolute event times even for non-divisor block sizes
by construction). Results recorded in docs/evidence/ctrl119-sweep.json.

**Result: PASS.** Release harness exits 0 at every block size
64/128/256/512 — every internal release/sustain enforcement holds
identically across the sweep. Evidence CSVs per block size in
docs/evidence/forge-capacity-{64,128,256,512}.csv.
