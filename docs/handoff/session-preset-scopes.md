# RE-SESSION-42 — preset vs session restoration scopes

Queue item RE-SESSION-42 (input O+H, destination Plugin). Result:
**PASS 9/9** — `docs/handoff/check_session_preset_scopes.py`; reproducible
fixture embedded in `docs/evidence/session-preset-scopes.json`.

Scope comparison on disposable envelopes:

- preset envelope (version+set+matrix) restores exactly {scalar, program}
  — NO performance scope
- session envelope additionally carries performance state (eight macro
  positions, LFO phase, modulator values) — restores {scalar, program,
  performance}; the exact difference is the performance scope
- loader fails closed on unsupported version and missing set
- scalar granularity: an individual control value decodes independently
- performance macros round trip byte-identically through session
  serialization
