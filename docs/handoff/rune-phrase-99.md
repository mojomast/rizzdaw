# RE-PHRASE-99 — e1c17284 session/commands test run

Queue item RE-PHRASE-99 at cumulative `e1c172843cf9f1de3d60c276acb5e88dcb917cf3`.
Result: **15/15 green after environmental correction** — reported to Linux
in PR #2 comments 7871387793/7871411922.

- `commands::` incl. all three rehearse_tests pass
- `session::tests::relocation_replaces_stale_recent_entry` initially RED
  3/3 — root-caused as a checkout-location artifact: `recents::is_internal_path`
  excludes temp_dir() and the build tree is `/tmp/pinG` (below temp).
  Rerun with process-local TMPDIR at a dedicated scratch subdirectory:
  **PASS**. Not a product defect; exclusion deliberately kept.
