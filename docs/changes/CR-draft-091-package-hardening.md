# 0.9.1 package-only hardening — reproducibility, MSI, changelog and preflight

**Status:** Draft contingency contract, 2026-12-19. **No active owner authorization.** The earlier reference `7859800957` is not a durable GitHub decision record; current owner direction is to preserve exact `251cba2f` and `f2958f1e...`, advance isolated engineering only, and keep publication HOLD. Do not respin, produce/deliver an MSI, replace the frozen artifact or run another rehearsal on this CR alone.

## Reason

Release Engineering inspection of the accepted unhardened baseline ZIP
`f2958f1e81bb1ee81e73945a68ff31453131a59ec8a66ead8652f6e7aaed19e5` shows all
three packaged executables carry nonzero COFF timestamps exactly matching the
producer link/output wall-clock times:

- `rizzdaw-cli.exe`: PE timestamp `2026-12-19T02:15:45Z`
- `rizzdaw.exe`: PE timestamp `2026-12-19T02:16:38Z`
- `studio.exe`: PE timestamp `2026-12-19T02:23:53Z`

Evidence: `docs/evidence/091-final-rc4-binary-reproducibility-review.json`.
ZIP repack reproducibility is already independently proven, but executable
byte reproducibility is not. No owner greenlight is currently recorded. This is isolated engineering for a possible later
distribution-packaging decision only.

## Proposed behaviour if later authorized

Only after a new durable owner decision, produce a hardened successor artifact set without any production runtime-source delta:

1. Normalize PE/COFF timestamps in `studio.exe`, `rizzdaw.exe` and
   `rizzdaw-cli.exe` to a declared deterministic value (preferred zero), either
   through reviewed linker reproducibility controls or a tightly scoped
   post-link packaging normalization step. Record the method exactly.
2. Prove deterministic executable rebuilds: at least two clean rebuilds of the
   exact runtime source produce identical byte counts and SHA-256 values for all
   three executables, and those outputs match the packaged executables exactly.
   Record builder, clean-checkout state, exact command, exit status and
   toolchain environment for each run.
3. Produce the MSI as a separately identified artifact from the portable ZIP.
   Record exact filename, bytes, SHA-256, OLE compound-file validation and
   installer metadata evidence. Do not reuse or mutate the baseline ZIP hash.
4. Copy the final/non-draft changelog or release-note text into the package
   root. It must preserve the owner-directed display requirement, first-run
   Welcome versus packaged Night Market wording, inherited second-F12 behavior,
   upgrade/rollback limits and MPL source-availability statement.
5. Run package preflight validation on the exact clean source before assembly:
   required inputs present, output location fresh, exact source pinned, no
   runtime-source delta, toolchains recorded and failure status propagated.
6. Preserve existing runtime evidence reuse. No new rehearsal matrix is
   required solely for these package-only changes; changed packaged bytes still
   require archive/hash/manifest, transfer and native smoke verification on the
   successor artifact set.

## Acceptance evidence

Use `docs/handoff/091-package-hardening-evidence.template.json` and validate
with:

```bash
python3 -B docs/handoff/check_package_hardening_evidence.py \
  <PACKAGE_HARDENING_EVIDENCE_JSON> \
  --expected-source-revision <EXACT_RUNTIME_SOURCE_COMMIT> \
  --expected-source-tree <EXACT_RUNTIME_SOURCE_TREE> \
  --package-root <HARDENED_EXTRACTED_ROOT> \
  --msi <HARDENED_MSI> \
  --expected-msi-sha256 <HARDENED_MSI_SHA256> \
  --json <OUT>/package-hardening.json
```

The consolidated verifier can validate this evidence only when `--require-package-hardening` and the evidence/MSI inputs are explicitly supplied. It is deliberately not required by current C1 `--require-complete`; see `docs/handoff/091-final-verifier-invocation.md` §7.

## Compatibility and scope

No file-format, persistence, plugin, audio-runtime or user-visible behavioral
change is authorized by this CR. Physical/interactive gates already pending
remain pending. The accepted `f2958f1e...` ZIP remains the frozen private C1 artifact. This CR does not supersede it or authorize any replacement.
