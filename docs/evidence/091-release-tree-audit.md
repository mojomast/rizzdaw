# 0.9.1 release engineering · baseline release-tree audit

Date: 2026-12-17 UTC. Agent: Release Engineering, Linux cloud VM.

## Scope

This is a baseline audit of the **already released** `v0.9.0` Windows ZIP. It
does not validate the 0.9.1 candidate; no candidate ZIP exists yet. The result
is used to prevent accidental carry-forward of distribution defects.

Input artifact from the GitHub release:

- `rizzdaw-0.9.0-windows-x64.zip`
- SHA-256 `657779a9fe83549ad8e3fd63e00fe8828c82ebb4d1a13cd854d485f7c54d7592`
- the published `SHA256SUMS.txt` contained the same digest

## Command actually run

```sh
cd /home/ubuntu/work/release-audit
python3 -B /home/ubuntu/repos/rizzdaw/docs/handoff/audit_release_tree.py \
  rizzdaw-0.9.0-windows-x64.zip \
  --profile rizzdaw-0.9.0 \
  --json audit-0.9.0.json
```

Outcome: exit 1, as expected for a failed audit. The command wrote
`audit-0.9.0.json`; the committed copy is
[`091-release-tree-audit-0.9.0.json`](091-release-tree-audit-0.9.0.json).
Committed JSON SHA-256 at the time of writing:
`661f5869bd752989ed68f27407f17537a29542870a38be618cc9685aaa5be588`.

## Result

- 491 payload files inventoried.
- 0 missing baseline-required entries.
- 0 warnings.
- 3 errors, all the same class: Python source outside the shipped MCP bridge.
- `rizzdaw.exe` SHA-256
  `69d8d7fede1464824ccfe1f5b60959ec25da7f35e6c47b1138037fa872f3dd26`,
  33,565,696 bytes.
- `rizzdaw-cli.exe` SHA-256
  `565becef338ee4fceb11b097cec20ad409d84f8fa5dc796a612004e00cc6825f`,
  7,771,648 bytes.

Errors:

1. `examples/factory/generate.py`
2. `examples/factory/score.py`
3. `examples/factory/sound.py`

These are source generators for the factory library. They require development
packages (`numpy`/`scipy`) and are not user-facing runtime assets. The draft
0.9.1 packaging CR already says not to copy source generators; the audit now
makes that detectable in every future package.

No credential patterns, absolute developer paths, linked entries, cache/build
artifacts, internal evidence trees, or unexpected top-level entries were found
in the 0.9.0 ZIP by this audit.

## Limitations

- The audit does not execute Windows binaries or establish authenticity.
- Text scanning is limited to text-like files of at most 2 MiB.
- The audit is a contamination/inventory gate, not a replacement for
  `check_091_assets.py`, `smoke_091_cli.py`, license review or native Windows
  verification.
