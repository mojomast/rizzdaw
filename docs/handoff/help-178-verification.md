# RE-HELP-178 — CLI stale help diagnostics (fallback)

Pin `bcd2735a8be6e099c9806426ade4c4349539e7a5`, freshly built `rizzdaw-cli` 0.9.1.
**PASS — no stale help found.**

- Every documented usage command dispatches: style/beat/chains/analyze/listen/
  critique/review/align/new-song/render/validate/info/inspect/overview/actions/
  plan/apply/scan-plugins all reach their handlers (usage errors exit 64
  exactly as documented; `--help`/`--version` exit 0, version prints 0.9.1).
- Documented-but-subtle flags verified live: `--trust-instruments` is accepted
  by the render parser (reaches media resolution on a real project, no usage
  error); PPQ claim "960 per beat" matches rizz-core `PPQ = 960` exactly.
- Undocumented commands are intentional private protocols, matching the
  documented scan-plugins `--one` precedent: `workshop-report` is a private
  bridge adapter (source: "Private bridge adapter. The bridge owns the
  isolated, immutable directory…"), and the worker render mode is internal.
- Exit-code table accurate: unknown subcommand → 64, missing args → 64.
