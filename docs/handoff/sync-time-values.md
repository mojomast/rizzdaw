# RE-SYNC-55 — free/sync time value verification

Queue item RE-SYNC-55 (input O+V, destination Interface). Result:
**PASS 8/8** — `docs/handoff/check_sync_time_values.py`; probed states in
`docs/evidence/sync-time-values.json`.

Canonical enumeration pinned at pin V: exactly 22 values — `free` first,
then seven base divisions 1/1..1/64 each with systematic `D` (dotted) and
`T` (triplet) variants.

Findings:

- all 22 enumerated values validate and round trip; triplets and dotted
  labels derive systematically from the bases
- switching free -> sync -> free is lossless with no residue state
- unsupported states all flagged: unsupported divisions (1/3, 1/128),
  double-dotted, lowercase-t variant, empty, case variants (FREE/Free),
  trailing whitespace — matching is exact and case-sensitive
