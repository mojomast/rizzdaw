# RE-BEAT-163 — drum grid overlay toolbar + session template cancel

Pin `ee161cdfba9433e7f185dc741d82415e18f11759` (tree
`512c65a7db13acf2463c99ef2413cba6834aa017` — exact match), warm target,
verification only.

- `--bin studio drums::tests` **5/5 PASS** — the RE-BEAT-162 failure
  (`assert_ne!(beat, variation)` at drums.rs:917 — Variation click did not
  produce a distinct selected clip) is corrected: the full
  build/navigate/edit/undo chain passes.
- `--bin studio session::tests` **10/10 PASS** — including the
  cancelled-template coverage; no Append notice appeared in any output.
- `--lib session::tests` matches 0 tests (groups are bin-only; noted, not a failure).

Zero compile errors. Branch untouched.
