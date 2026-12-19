# RE-BUNDLE-15 — deterministic package metadata variance classifier

Queue item RE-BUNDLE-15 (input Z, destination Linux): classify
reproducibility differences using synthetic PE/ZIP pairs — timestamp, order,
permissions, actual payload drift including nested mutations; never
normalize shipping bytes. Result: **PASS 12/12**.

Classifier `docs/handoff/check_bundle_variance.py` (`classify(a,b)`);
fixtures `docs/handoff/bundle-variance-fixtures/`; evidence
`docs/evidence/bundle-variance-evidence.json`.

ZIP analysis is byte-level and order-sensitive (central directory parsed in
stored order, no zipfile normalization); PE analysis attributes differing
bytes to COFF TimeDateStamp / CheckSum fields vs genuine payload at field
level. Nested zips recurse. Read-only proven: input hashes verified across
every classification. Compound control proves timestamp noise can never mask
real payload drift. Scope: synthetic fixtures only; no shipping artifact was
repackaged, normalized or rewritten.
