# Forge portable-state compatibility checker

Release Engineering use only. This is an offline cross-pin evidence check; it does not edit or execute adapter tests, produce a package, authorize distribution or prove host runtime compatibility.

Validate the exact Plugin (`P`) and Integrator (`S`) pins:

```bash
python3 -B docs/handoff/check_forge_portable_compat.py \
  --repo "${RIZZDAW_REPO:-.}" \
  --plugin-revision faff3555a19c7a77c2a94cc6620a79cf86bb3596 \
  --integrator-revision 7336051e0a9ec8ea336675f841c773e2e9dce5b5 \
  --self-test \
  --json "$OUT/forge-portable-compat.json"
```

Requires Python `jsonschema` with Draft 2020-12 support (the same validator family used by the canonical schema contract). The checker independently re-expands canonical preset patches, maps matrix recipe/version/program evidence, validates portable patch schema and dependent matrix-route constraints, compares exact/legacy portable pairs, round-trips synthetic via-scaled route and matrix-depth-override state, binds the pinned integrator route/print-key evidence statically, and proves mutation detection in-process.

Fixture-proven negative behavior:

- stale fixture patch fingerprint: fails `forge-portable-fixture-fingerprints`;
- a consistently rewritten but non-canonical lost route: fails `forge-portable-canonical-patch-map` and `forge-portable-canonical-preset-reference-map`;
- wrong normalized factory-program position: fails `forge-portable-program-version-map`;
- canonical recipe implementation drift hidden by unchanged portable revisions: fails `forge-portable-recipe-implementation-alignment`;
- stripped synthetic `via`: detected independently as the `via` mutation class;
- stale synthetic matrix depth override: detected independently as the `depth` mutation class.

The current passing evidence is `docs/evidence/forge-portable-compat-evidence.json`. It covers 338 corpus route rows across 256 positive cases with no lost route observed, plus one synthetic exact/legacy portable pair carrying a slot-2 `env3` route to `osc2.pos` with `via: macro8` and a distinct normalized `matrix.2.depth` override. The original positive portable corpus still has no direct via-scaled routes or matrix depth overrides; those shapes are covered only by the explicit synthetic round-trip fixtures and pinned integrator evidence, not by a host rerun.
