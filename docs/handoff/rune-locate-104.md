# RE-LOCATE-104 — a3169869 session/recents test run

Queue item RE-LOCATE-104 at exact correction `a316986977719281db8b148be327d3d8be164971`,
warm target, clean checkout. Result: **ALL GREEN**.

- `cargo test --locked --bin studio -- session::tests recents::tests` under
  normal temp policy: **15/15 pass** — including
  `relocation_replaces_stale_recent_entry` now green under normal policy
  (fixture no longer temp-dir-sensitive)
- isolated rerun with process-local dedicated TMPDIR (eligible path):
  **1/1 pass**
