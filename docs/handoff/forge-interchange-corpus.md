# RE-INTEROP-13 — consumer interchange corpus

Queue item RE-INTEROP-13: extend the offline checker into a consumer
interchange corpus — edited two-oscillator preset, ENV1, sync LFO, via/depth
and non-factory identity — directly runnable vectors with exact expected
canonical fields, rejecting route loss and double expansion. Delivered to both
hosts. Inputs: RE `5dde374f` + Studio `1422144e…` + Plugin `876a0d09…`.

## Result: PASS — 24/24

Checker `docs/handoff/check_forge_interchange_corpus.py`; corpus
`docs/handoff/forge-interchange-corpus/` (13 generated files + README);
evidence `docs/evidence/forge-interchange-corpus-evidence.json`.

## What the corpus pins

Five positive patch JSON v1 vectors, each schema-valid against the
byte-identical schema at both consumer pins, each with exact expected
canonical fields in `expected/`:

- **edited-two-osc** — factory preset `Wobble 1/8T` with both oscillators
  edited (non-default tables `Felt Tooth`/`Side Lit`, warp modes, unison 3,
  detune 31 cents, curve `0.25·16^0.7`).
- **env1** — full ENV1 lane: attack linear `x·10` (0.2 s), decay/release
  exponential `0.001·20000^x`, curves `200x−100` (+50/−50/0), legato
  retrigger, route env1→filter1.cutoff depth +0.6.
- **sync-lfo** — LFO1 synced `1/8T` (triplet divisor 8), two-step rate
  pattern (`hold` then sync `1/16`), width affine `0.01+0.98x`, route
  lfo1→osc1.pos depth −0.4.
- **via-depth** — the matrix override interaction: route slot 2
  env3→osc2.pos **via macro8** with route-entry depth −0.5, plus
  `matrix.2.depth = 0.75` wire override. Exact canonical result: depth
  **0.5** (`2·0.75−1` applied exactly once, replacing the route entry),
  via macro8 retained.
- **non-factory-identity** — no preset key, non-default recipe identity on
  both oscillators (`Underpass Choir`/`Rope Burn`), polyphony 8.

## Consumer contract pinned at both host pins

`fn apply` of `forge_patch.rs` is byte-identical across Studio `1422144e` and
Plugin `876a0d09`; the schema is byte-identical; twelve textual contract pins
(depth conversion `2w−1`, inactive-override `as_mut()?` rejection, envelope /
cutoff / curve / free-hz exponentials, LFO step signed conversion, width
affine, duplicate-key rejection, pattern-requires-sync) hold at both pins;
catalog descriptor `matrix.N.depth` is signed `-1..1` Linear.

## Route loss — rejected and detectable

- `negative/route-loss-inactive-override.patch.json` (routes stripped,
  override retained) MUST be rejected: `matrix.N.depth` on a slotless index
  is an inactive control and the binder refuses the whole patch. Verified:
  `set.matrix.2.depth: unsupported parameter or value`.
- `negative/route-loss-silent-shrink.patch.json` (routes and override both
  stripped) loads but yields an empty matrix — comparing canonical fields
  against the intact expectation exposes the loss. Consumers MUST compare
  routes, not just scalars.

## Double expansion — three defective chains documented

`negative/double-expansion-chains.json`: for wire 0.75 the correct canonical
depth is 0.5. None of the defective chains reproduce it: reconverting the
canonical result as wire yields 0.0; misconverting the already-canonical
route depth −0.5 yields −2.0 (outside `−1..1`, tripping the binder's own
range check); inverse-direction misapplication yields 0.75. Any consumer
output matching a chain result is defective in the named way.

## Scope and honesty notes

- Offline fixtures only; **no host was rerun** and no consumer binary was
  executed by RE. The vectors are directly runnable by both hosts through
  their canonical binder path (Studio draft application; adapter
  `replace_patch`/session restore).
- The Python canonical model mirrors `forge_patch.rs` formulas that are
  textually pinned at both consumer pins on every run; if either consumer
  drifts, the pins fail rather than the model silently following.
- Regeneration rule per README: corpus bytes are the contract; never
  regenerate to hide drift.
