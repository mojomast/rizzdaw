# Forge portable session-state fixture corpus

This directory is the independent cross-host exchange artifact for Forge VST3
session restoration. Fixture bytes are exact JSON session envelopes: consumers
must pass each file's bytes to `IEditController::setComponentState` without
reformatting, parsing/re-serializing or changing line endings.

`matrix.json` is the machine-readable index. It pins:

- 48 canonical recipe identities (exact name, family, semantic revision and
  catalog version);
- 128 canonical factory preset references and patch hashes;
- 352 positive cases: exact and legacy sessions for every preset and recipe;
- 176 exact/legacy cross-version pairs sharing identical patch and parameter
  hashes;
- 15 negative cases expected to reject without changing serialized state or
  the active render generation.

Positive exact fixtures contain complete `recipes.osc1` and `recipes.osc2`
identities. Positive legacy fixtures omit the complete `recipes` field and
represent pre-identity compatibility input. Legacy input may load, but a host
must not silently treat it as proof of exact recipe revision parity.

Negative fixtures cover malformed JSON, duplicate object keys, partial or
unknown identities, revision/catalog mismatches, patch-reference mismatches,
invalid patches and malformed parameter representations. The acceptance test
requires every rejection to leave both the serialized state and rendered audio
bit-identical to an unaffected reference instance.

The numeric contract requires correctly rounded JSON float parsing. Forge uses
serde_json's `float_roundtrip` feature because normalized program values such
as `12/127` otherwise can decode one ulp away from their serialized exact
representation.

Regenerate after an intentional canonical catalog, preset or state-contract
change from the plugin workspace:

```sh
FORGE_WRITE_PORTABLE_STATE_FIXTURES=1 \
  cargo test portable_state_fixture_matrix_matches_live_behavior -- --nocapture
```

Then review the complete fixture diff. Never regenerate to hide an unintended
patch, recipe, parameter or session-format drift.

Validate without writing:

```sh
cargo test --locked portable_state_fixture_matrix_matches_live_behavior -- --nocapture
```
