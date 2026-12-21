# RE-RAMP-63 — stepped automation across clips

Queue item RE-RAMP-63 (input O+N, destination Linux). Result:
**PASS 8/8** — `docs/handoff/check_stepped_automation_lane.py`; evidence
in `docs/evidence/stepped-automation-lane.json`.

Findings:

- tick/value/shape serialize byte-exactly for lanes spanning two clips
- stepped semantics exact at the clip join: value holds to the last tick
  before the boundary and the join-tick point engages exactly at the
  boundary — no one-tick lag
- malformed endpoints all rejected with named errors: negative ticks,
  out-of-range values, unknown shapes, non-increasing ticks
- validation never mutates the lane; tick 0 is a valid endpoint
