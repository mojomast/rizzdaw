# CR-draft: portable Forge wavetable recipe identity

## Reason

Forge session state must prove that a restored patch uses the same wavetable
recipe revision that authored it. Current patch state stores exact recipe
names, but a future semantic change to a recipe could reuse that name. The
worker-computed `Bank::fingerprint()` cannot become the portable session
identity: recipe frames are generated through `rustfft` with CPU/backend-
dependent rounding, so identical source recipes can produce different bits on
different machines.

This blocks the M2 “complete session state restoration” claim for independently
distributed Forge plugins and affects the shared native instrument, VST3 and
future CLAP adapter.

## Old behaviour

- `rizz-dsp::forge::recipes::Recipe` exposes `name`, `description`, `family`
  and private catalog colour; generated frames are the runtime artifact.
- `rizz-engine::forge_node::Bank::fingerprint()` hashes generated frame content
  once on the worker. It is a useful local cache identity, not a portable file
  format or cross-machine version contract.
- Forge patch JSON stores table names in `set` (for example `"osc1.table"`),
  with no recipe catalog or per-recipe semantic revision.
- No public contract defines whether restored state must reject, migrate or
  approximately accept a recipe whose semantics changed.

## New behaviour

Add an integrator-owned, deterministic recipe identity contract independent of
generated sample bits:

1. Every canonical recipe has an exact immutable `name` plus explicit nonzero
   integer semantic `revision`. Current v1 names/revisions are pinned in a
   no-DSP fixture so accidental catalog drift fails before serialization work.
2. Any change to recipe mathematics, harmonic count, phase behavior, seeds,
   normalization, mip generation or meaning of the morph position must increment
   that recipe's revision. Editorial description-only changes do not.
3. The catalog has an independent schema/version constant describing the
   identity format itself. Schema version is not a substitute for per-recipe
   semantic revisions and does not imply that every recipe changed.
4. Public read-only identity data is available without generating frames,
   preferably as a compact value such as:
   - `name: &'static str`
   - `family: Family`
   - `revision: u32`
   - `catalog_version: u32`
5. Patch/session state records exact identities for every referenced table,
   including omitted default table fields, both oscillators and every table
   reference emitted by expanded factory presets. Restoration validates all of
   those identities before binding or publication:
   - exact match: canonical restore;
   - whole identity-field absence in an older file: legacy classification,
     never a silent rewrite and never exact parity inferred from the current
     recipe name alone;
   - malformed or partial identity data: reject;
   - unknown recipe name or revision: reject;
   - known different revision: migrate only through an owner-approved semantic
     mapping, otherwise restore as explicitly classified non-parity/compatibility
     state rather than claiming exact sonic restoration.
   Validation failure preserves the currently published render/parameter
   generation unchanged.
6. `Bank::fingerprint()` remains a worker-local generated-content diagnostic
   and is documented as non-portable. FFT/output/frame hashes are never
   serialized or accepted as recipe identity.

The exact Rust type names and module placement are integrator decisions. The
important contract is stable source-level identity, not generated-frame bits.

## Affected crates and tasks

- `rizz-dsp` — recipe catalog metadata and identity contract.
- `rizz-engine` — patch binding/restoration validation and any migration hook.
- `plugins/forge-vst3` — session-state encode/decode and parity evidence.
- future `plugins/forge-clap` — same shared state contract.
- native Forge persistence/editor owners — shared migration/classification UX.

## Compatibility impact

This is an additive contract for newly written state. Older state that only
contains table names needs an explicit legacy classification. No generated
audio, voice allocation or DSP behavior should change when the identity feature
is introduced by itself.

A persistence migration may be needed if native `.rizz` or preset files embed
Forge patch JSON. That migration should write current revisions for known exact
matches, but must not claim compatibility for unknown or already-modified user
recipes without owner review.

## Checks to rerun

- `./scripts/check.ps1` on the integrator branch.
- `cargo test --locked -p rizz-dsp -p rizz-engine`.
- `cd plugins/forge-vst3 && FORGE_PLUGINVAL=/path/to/pluginval cargo test --locked`.
- Plugin state restore tests covering exact identity, whole-field-absent legacy
  state, omitted defaults, both oscillators, expanded factory references,
  unknown recipe, changed revision, malformed/partial identity rejection and
  preservation of the current generation on rejection.
- A no-DSP fixture pinning all v1 recipe names and nonzero semantic revisions.
- Native patch/preset round-trip tests once native persistence adopts the field.
- The bitwise parity matrix must remain unchanged when no recipe semantics
  change.

## Status

owner-approved and implemented on `task/forge-plugin`; final integration review
remains with the PR rather than this draft. Implementation uses
`rizz-dsp::forge::recipes::{RecipeIdentity, identity, CATALOG_VERSION}` and the
shared host-neutral session codec in `rizz-engine::forge_live`. Newly saved
exact state writes both oscillator identities; whole-field-absent old state is
explicitly legacy and malformed/partial/unknown/mismatched identity is rejected
before generation publication. No FFT/frame hash is serialized.

Linux has published a catalog witness at `12787b1f2efc61af3114c4bd72589212c3cccecc`
(`crates/rizz-engine/tests/recipe_catalog.rs`) covering 48 exact recipe
names/families and both oscillator references across 128 expanded factory
presets, including implicit `Basic`. That witness is fixture-only and does not
yet define semantic revisions, session serialization or proof of equivalent
recipe mathematics; it is useful drift evidence but not a substitute for this
identity contract.
