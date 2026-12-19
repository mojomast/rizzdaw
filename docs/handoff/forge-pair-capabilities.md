# RE-PAIR-16 — consumer section capability comparison

Queue item RE-PAIR-16 (input Z+U+F, destination both hosts). Result:
**PASS 11/11** — `docs/handoff/check_forge_pair_capabilities.py`, machine
report `docs/evidence/forge-pair-capabilities.json`.

Findings:

1. **No unsupported controls**: no consumer layer references a non-catalog
   key. Plugin scalar local tables: 82 declared keys all canonical.
2. **Capability divergence located**: Studio pin U's rizz-vm forge layer
   lacks 8 modules the Plugin pin F has (browser, rotary, lfo, matrix,
   oscillator, peak, matrix_evidence, topology). Coverage: plugin-rizz-vm 111
   keys bound, plugin-scalar 83, studio-rizz-vm 51, studio-surface 35 (of 394
   canonical). Missing coverage is informational — consumers expose subsets —
   but the module-level divergence is a concrete consumer-capability gap for
   Interface disposition.
3. **Schema↔catalog divergence located** (for Interface/Plugin disposition,
   not a consumer misbind): the patch schema accepts `fm.*`, `ring`, `sub.*`,
   `noise.*` control families that have no catalog descriptor and that the
   canonical binder rejects — schema-valid but binder-rejected input class.
4. Catalog byte-identical across both pins; 4 family templates pinned at
   both; expansion count exactly 394.
5. Mutation controls: partial osc1/osc2 index swap shifts the missing-
   coverage set detectably; bad-taper mutation (Log→Linear on osc.curve)
   flags exactly the mutated key.

Scope: offline static analysis; no consumer binary executed. Rate-pattern
keys are structural non-descriptor controls by design and excluded; media
filenames excluded from key extraction.
