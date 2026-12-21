# RE-ATOMIC-28 — preset interchange file lifecycle

Queue item RE-ATOMIC-28 (input O+U, destination both hosts). Result:
**PASS 17/17** — `docs/handoff/check_preset_file_lifecycle.py`, machine
report `docs/evidence/preset-file-lifecycle.json`. Executable lifecycle
harness in disposable directories; threaded writers and crash injection.

Canonical protocol pinned from pin U `preset.rs write_file`: uuid-suffixed
temp in the target directory, write+sync_all+close, atomic rename, temp
cleanup on error.

Executable findings:

- **Concurrent overwrite** (8 threaded writers): no temp collisions
  (uuid names), final content is always one complete writer payload — never
  a torn interleave, because rename is atomic; no residue.
- **Interrupted replace** (crash after write, before rename): target
  content preserved exactly; leaked temp is recognizable by the `.tmp-`
  prefix for janitor sweep.
- **Stale selected identities**: content-hash selection detects
  replacement; identical-content rewrite preserves identity (consistent
  with render-key revert semantics). **Exposed transition for host
  owners**: path/name-only selection cannot distinguish replacement —
  hosts must select by content identity.
- Missing directory fails closed with no partial state.

No failing transitions found in the canonical protocol itself; the single
exposed risk is host-side name-only selection.
