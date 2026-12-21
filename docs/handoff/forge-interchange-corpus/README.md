# Forge consumer interchange corpus (RE-INTEROP-13)

Directly runnable patch JSON v1 vectors with exact expected canonical fields,
for verifying that both Forge consumers — the Studio host surface and the
VST3 adapter — expand identical interchange input into identical canonical
semantics. Offline fixtures only; no host reruns were performed by RE.

Consumer pins at generation:

- Studio `1422144e4304af85f890e97ca8edafc51b34de18` (tree `a3cfc6881c676b95e568cb98e4ec6e4caf078897`)
- Plugin `876a0d09c7c2278dffa0e8f53c49e2d13cc4ce82` (tree `94b255812c448b52cd08ebd3117a43415d28ecc1`)

Both pins share a byte-identical `fn apply` body in
`crates/rizz-engine/src/forge_patch.rs` and a byte-identical
`docs/schema/forge-patch.schema.json` (SHA-256 prefix `edb3c390002d1d0e`);
the checker re-pins this on every run.

## How a host consumes the corpus

1. Feed each `positive/*.patch.json` byte file to the consumer's patch loader
   (the canonical binder path: Studio draft/audition application, or the
   adapter `replace_patch`/session patch restore). The input MUST be accepted.
2. Compare the resulting semantic state against the sibling
   `expected/*.expected.json`: every scalar, route (slot, source, via, dest,
   canonical signed depth), pattern, envelope, oscillator and voice field must
   match exactly. `null` means the control was not exercised by the vector and
   retains the consumer-independent default.
3. Feed each `negative/*.patch.json`: `route-loss-inactive-override` MUST be
   rejected (`matrix.2.depth` overrides a slot with no route — the binder
   treats the control as inactive and refuses the whole patch). Silent
   acceptance is a route-loss defect. `route-loss-silent-shrink` loads, but
   its canonical state has an empty matrix — comparing it against the intact
   `via-depth` expectation exposes dropped routes.
4. `negative/double-expansion-chains.json` documents the defective conversion
   chains for matrix depth. Canonical contract: `matrix.N.depth` in `set` is a
   normalized wire scalar; canonical signed depth is `2*wire - 1` applied
   exactly once, overriding the route-entry depth. Route-array depths are
   already canonical signed `-1..1` and never pass through the wire
   conversion. A consumer producing any of the chain results is defective in
   the named way; one chain lands outside `-1..1` and must trip the binder's
   own range validation.

## Regeneration

```sh
python3 docs/handoff/check_forge_interchange_corpus.py         # validate
python3 docs/handoff/check_forge_interchange_corpus.py --write  # regenerate
```

Never regenerate to hide unintended drift: the corpus bytes are the contract.
Review any diff as a semantic change to the interchange agreement.
