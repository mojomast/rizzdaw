# RE-DICT-25 — matrix source/destination compatibility check

Queue item RE-DICT-25 (input O+I, destination Interface). Result:
**PASS 19/19** — `docs/handoff/check_matrix_compat.py`, machine report
`docs/evidence/matrix-compat.json`.

Executable compatibility surface mirrored from pin I:

- **Destinations**: exactly 7 valid v1 route dest keys (filter1/2.cutoff,
  osc1/2.pos, osc1/2.level, glide.time). All other descriptor keys
  unsupported as destinations. **Renamed-alias class confirmed**: the
  registry-prefixed form `forge.filter1.cutoff` is NOT a valid v1 route
  dest — the M2 namespace is not an alias.
- **Sources**: 22 valid (7 static + env1-3 + lfo1-4 + macro1-8); ordinal
  forms reject 0/out-of-range/leading zeros. 22×7 = 154 combinations
  enumerated.
- **Scope violations** (fixpoint dependency analysis mirrored): local
  source targeting a global LFO violates; constant never creates
  dependencies; indirect chains through macros (velocity→macro1,
  macro1→global lfo1) surface at the consuming slot; via-carried chains
  equally; depth-targeting propagation confirmed — constant→global-lfo1 is
  clean alone but violates once a local source modulates that slot's depth.
- **Disabled slots** (None) are inert; empty matrix violation-free.
