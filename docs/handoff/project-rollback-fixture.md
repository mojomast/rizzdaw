# Project upgrade/rollback offline fixture

Release Engineering handoff for QA. This checker executes headless CLI binaries against disposable copies only. It does not prove installer migration, GUI recovery dialogs/autosave UX, hardware, shell integration or publication readiness.

Canonical RE-ROLLBACK-04 invocation, using the exact released/old CLI, candidate/new CLI and an empty work directory:

```powershell
py -3 -B docs/handoff/check_upgrade_rollback.py `
  <OLD_RIZZDAW_CLI> <NEW_RIZZDAW_CLI> `
  tests/fixtures/projects/v0-synthetic.json `
  <EMPTY_WORKDIR> `
  --require-older-schema `
  --json <REPORT_JSON>
```

Linux/macOS use the same argument order with `python3 -B`. The input is intentionally the synthetic pre-v1 fixture. The checker copies the whole source project directory, never mutates the repository fixture, writes only sibling outputs inside the disposable copy, and requires hard-link-capable output publication just like `rizzdaw-cli apply`.

A passing `--require-older-schema` run has 39 passed rows and proves:

- valid older input opens and migrates through both CLIs;
- the upgrade is a separate sibling copy and the original hash is unchanged;
- upgraded and rollback project information round-trips consistently;
- the upgraded copy can be represented as current schema-v1 JSON;
- a hash-damaged `.rizz` container is rejected by `inspect` and `apply` with `invalid_project`, creates no output and retains its exact input hash;
- a compatible future-schema project opens with `read_only=true`, but `apply` rejects the write with the exact read-only banner, creates no output and retains its exact input hash;
- the original source hash is still unchanged after all probes.

The current-format control invocation omits `--require-older-schema`, uses `tests/fixtures/projects/sample-v1.rizz`, and has 38 expected passed rows. Harness evidence is in `docs/evidence/project-rollback-fixture-evidence.json`; that evidence validates the checker at the L/N pins but is not a substitute for QA's exact released-old versus candidate-new CLI run.
