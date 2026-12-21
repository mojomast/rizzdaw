# Forge notice-scope delta checker

Release Engineering use only (RE-SCOPE-09). Offline derivation of runtime-notice versus build-only scope from the locked Windows dependency inventory; no package production, no distribution.

```bash
python3 -B docs/handoff/check_notice_scope.py \
  --inventory docs/evidence/forge-6196e56-windows-inventory.json \
  --json "$OUT/notice-scope.json"
```

Derivation rules:

- **runtime-notice rows**: packages with `runtime` in scopes — transitively linked into the distributed module; a missing license expression is a *missing runtime license* finding.
- **build-only rows**: packages scoped only `build`/`compile`/`root` — build scripts, host tools and the proc-macro chain are never linked into the artifact; the same missing metadata is a *build-only difference*, never a runtime-notice finding.

Current derivation at W `6196e56e`: 84 locked packages partition exactly once — 69 runtime-notice rows, 15 build-only rows (4 build-host: autocfg, cc, find-msvc-tools, shlex; 10 compile/proc-macro: proc-macro2, quote, rustversion, serde_derive, syn ×2, thiserror-impl, tracing-attributes, unicode-ident, visibility; 1 root: forge-vst3 itself). Zero missing runtime license rows; zero build-only license differences.

Fixture-proven behavior: a runtime row losing license metadata is flagged as exactly one missing-runtime row; the same mutation on build-only `cc` is classified as a build-only difference and never a runtime-notice finding; a build-only row rescoped into runtime is detected as scope drift in the runtime partition.

Current passing evidence: `docs/evidence/notice-scope-evidence.json`. The authoritative license gate remains `cargo deny check licenses bans advisories`; this derivation is the notice-scope classification layer, not a replacement.
