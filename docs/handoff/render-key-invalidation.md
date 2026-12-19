# RE-PRINT-24 — render-key invalidation oracle

Queue item RE-PRINT-24 (input O+X, destination Linux). Result:
**PASS 16/16** — `docs/handoff/check_render_key_invalidation.py`, machine
report `docs/evidence/render-key-invalidation.json` with reference key.

Canonical composition mirrored from pin X `forge_print.rs`: key binds
revision/score(minus renderKey)/inputs/tempoBits/sampleRate (+midiFx when
present), object keys canonicalized via sort_all_objects, arrays ordered,
blake3 of canonical JSON. Ephemeral media/wrapper identities never hashed.

Findings per mutation class:

1. **Moved project media**: key stable — relocation with identical content
   cannot invalidate because ephemeral identities never enter the hash.
   Valid reuse.
2. **Changed automation**: invalidates correctly; exact revert reproduces
   the original key, so reuse after byte-identical revert is sound, not
   stale.
3. **Disabled macros — false-invalidation class confirmed**: the serialized
   rack enters the key wholesale regardless of bypass state, so changing a
   bypassed macro's value DOES change the render key although audio is
   unchanged. Reported for host disposition (safe direction: over-
   invalidation, never stale reuse). Absent rack vs empty rack also key
   distinctly.
4. **Reordered metadata**: object key reordering never invalidates
   (canonicalized); clip ARRAY reordering does invalidate — correct, not
   false, because order is audio-relevant through stable-sort lane ties.

tempoBits and sampleRate are always bound.
