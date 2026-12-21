# RE-CHOOSER-159 — delayed stem chooser return after project transition

Pin `e14d8409b0120b88ada696e9ec5b97d485eac4b4`. Actual studio-harness scratch
test (branch untouched). **PASS.**

- Stem folder chooser opened (`bounce-stems`); project transition simulated
  the same way the in-product journey tests do — whole `Studio` state
  replacement (fresh session id, fresh output state) while the native dialog
  is open.
- The delayed reply then arrives: **refused** — no stem export job started,
  zero files written under the chosen parent, output state clean.
- Guard mechanism (output.rs): the reply closure captures `session_id` at
  chooser open and silently returns when it no longer matches — plus doc
  pointer/rate/depth/range/selection equality re-verified before any render.
- Positive control: the in-product
  `stem_folder_chooser_guards_stale_replies_and_uses_the_preview` passes at
  this pin (fresh reply starts the export, publishes the set).
