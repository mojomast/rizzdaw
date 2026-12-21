# RE-METER-64 — send pan and reassignment

Queue item RE-METER-64 (input O+N, destination QA). Result: **PASS 8/8**
— `docs/handoff/check_send_pan_reassignment.py`; evidence in
`docs/evidence/send-pan-reassignment.json`.

Findings:

- pre/post-fader positions serialize distinctly; pan coexists as an
  independent domain
- mute never rewrites routing — pre-fader tap position survives mute
  semantics
- receiver reassignment moves exactly the target; position and db survive
  byte-exactly, unrelated sends untouched
- routing identities byte-exact after reopen; dangling targets detectable
  at load
