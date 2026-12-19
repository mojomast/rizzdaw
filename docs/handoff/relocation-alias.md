# RE-ALIAS-32 — relocation same-name alias oracle

Queue item RE-ALIAS-32 (input O+N, destination Integrator). Result:
**PASS 14/14** — `docs/handoff/check_relocation_alias.py`, machine report
`docs/evidence/relocation-alias.json`. Executable mirror with real files.

Canonical protocol pinned from pin N `collect.rs pick_destination`: probe
`stem.ext`, `stem (2).ext`, ...; reuse ONLY on exact content-hash equality;
never overwrite.

Executable findings:

- two same-name different-content files: first takes `kick.wav`, second
  displaces to `kick (2).wav`; both originals byte-exactly preserved
- exact-reference recovery: re-collecting either content reuses its own
  file in place — no copies, no cross-binding
- third distinct content takes the next free suffix; recovery is exact-hash
  only, near-names with wrong content never accepted
- corrupted target: a byte-flipped same-name file hash-mismatches and is
  NOT trusted — collector takes a fresh suffix and the recovered copy is
  byte-exact
- extensionless names suffix correctly
