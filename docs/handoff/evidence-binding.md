# Reusable evidence-binding checker

Release Engineering use only (RE-AUTO-06). Offline validation that build/evidence records bind toolchain, lock, commit, tree and module identity consistently; stale or mixed input is rejected; unchanged work is suppressed without ever accepting missing rows.

```bash
python3 -B docs/handoff/check_evidence_binding.py \
  --repo "${RIZZDAW_REPO:-.}" \
  --evidence docs/handoff/evidence-binding-fixture.json \
  --self-test \
  --json "$OUT/evidence-binding.json"
```

Evidence shape: a `workers` map (or single record) with rows `source` (full commit sha), `tree` (40-hex git tree), `lock`/`binary` (64-hex sha256 digests), `cargo`/`rustc` version strings. Extra rows are preserved but not part of the binding fingerprint.

Validation per record:

1. all required rows present — missing rows are rejected and can never be suppressed into acceptance;
2. `source^{tree}` equals the claimed tree (stale-tree rejection);
3. sha256 of `Cargo.lock` at the source commit equals the claimed lock (mixed-input rejection);
4. `rustc`/`cargo` strings report the pinned `rust-toolchain.toml` channel at the source commit;
5. digest shape checks for lock/binary and git object ids.

Batch verdicts: `accepted` (all records valid, new fingerprint), `suppressed` (all valid and byte-identical binding fingerprint to the prior acceptance — unchanged work), `rejected` (anything else). A well-formed change re-validates as new work; a malformed change is rejected; neither is suppressed.

The committed fixture carries the real worker evidence embedded in the pinned portable reference (live `6196e56e`, score `7336051e`) plus a record binding R `017daefe` commit/tree/lock/toolchain from verifiable git data. The R record's `binary` row is format-only — no module build exists at R.

Current passing evidence: `docs/evidence/evidence-binding-evidence.json` — 9/9 including self-tests for missing rows, stale tree, mixed lock, toolchain drift, suppression and non-suppression of changed work.
