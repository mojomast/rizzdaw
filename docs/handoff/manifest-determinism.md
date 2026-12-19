# Deterministic release-manifest fixtures

Release Engineering use only (RE-PROV-08). Synthetic fixtures proving the release-manifest digest contract; no new package, no host reruns.

```bash
python3 -B docs/handoff/check_manifest_determinism.py --json "$OUT/manifest-determinism.json"
```

Fixture-proven contract of `build_release_manifest.payload_sha256`:

- **shuffled order is identity-neutral**: directory trees created in reverse order, and ZIPs whose central-directory insertion order differs, yield byte-identical file records and the same payload digest — even though the ZIP container bytes themselves differ (the digest excludes container ordering, timestamps and host metadata by design);
- **tree/ZIP equivalence**: an extracted tree and its ZIP share one payload digest for the same payload;
- **missing entry fails**: dropping one entry changes the digest and artifact count;
- **changed bytes fail**: a same-length byte flip keeps size unchanged but changes the content hash and payload digest;
- **repeat control**: re-measuring an unchanged tree reproduces the exact digest.

Current passing evidence: `docs/evidence/manifest-determinism-evidence.json` — 6/6. These fixtures cover digest semantics only; they do not measure any real release artifact.
