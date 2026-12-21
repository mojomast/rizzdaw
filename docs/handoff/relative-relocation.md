# RE-RELATIVE-43 — relocation with disagreeing absolute fallback

Queue item RE-RELATIVE-43 (input O+N, destination QA). Result: **PASS 6/6**
— `docs/handoff/check_relative_relocation.py`; evidence in
`docs/evidence/relative-relocation.json`.

Resolution contract verified with real files:

- clean relocation resolves the relative hash-exact copy
- when the absolute fallback DISAGREES (stale divergent bytes at the old
  location), the relative hash-exact media still wins — the fallback never
  silently overrides
- when only the disagreeing absolute remains, resolution FAILS CLOSED
  (missing) rather than adopting divergent content; original files
  byte-identical afterward — never mutated
- corrupt (truncated) relative media rejected by the hash gate
- a hash-exact absolute fallback IS a legitimate resolution when the
  relative copy is absent
