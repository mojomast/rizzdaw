# S1 U06 · Compact modulation routing (#106)

Base: `afa702af8e863b22210d216f6fc5c598d9f2a18a` (`task/s1-ui01-u06-mod-routes`).
Static source classification only; no build or test was run in this worktree.

## Classification

`experimental/rune/src/studio/workspace_ui/mod_routes.rs` is **not mounted** in
ordinary Studio, and was left that way. The production modulation-route editor
is the cohesive Forge Matrix page in `experimental/rune/src/studio/forge/matrix.rs`,
backed by `rizz_vm::forge::Draft` and the shared `matrix_section_view` contract.

`mod_routes` duplicates route display/edit state with a standalone
`ModRoutesModel`/`ModRoutesHost` that lacks the canonical Forge details:

- no matrix slot, optional `via` source, per-slot depth override, automation
  lane, draft/stale-session revision, or Apply/undo transaction;
- `depth`/`base` are bare `f32` values without destination descriptors, tapers,
  physical units, or canonical source/via range math — its `extent` rule is not
  `Draft::modulation_travel`;
- its creation refuses duplicate source→destination pairs and invents pick
  cycling, whereas canonical Forge allows distinct slots to share a pair and
  binds edits to the occupied slot;
- its `disabled_reason` has no equivalent route state in Forge; route locks are
  stale-session, playback, or applied depth-lane guards, not "inactive"
  modulation.

Mounting it beside the Matrix would create a second route editor with divergent
semantics and independent interaction state, bypassing the existing stale-slot
and depth-lane guards. It remains source-only for preview experiments.

## Matrix modulation versus rack macro ownership

Matrix routes may name \macro1\..\macro8\ as their source or via, but that only
selects the modulation signal for the patch. Rack macro ownership and mapping
stay on separate extensions: \org.rizzdaw.music-rack\ (\MusicRack\),
\org.rizzdaw.forge-rack\ (\Mappings\, read through \orge_rack\ and written by
the \SetMacro\ \ForgeEdit\ variant), and \org.rizzdaw.rack-macro-lanes\n(ack.macro.N\ automation), as documented in \studio/forge.rs\,
\controller/forge.rs\, \crates/rizz-engine/src/music_rack.rs\,
\crates/rizz-engine/src/forge_node/lanes/rack.rs\ and
\crates/rizz-engine/src/rack/macro_lanes.rs\. Matrix editing does not edit or
claim rack macro ownership.

## Delivered behavior

No canonical Forge DSP, ParamBlock, mappings, automation semantics, schema, or
engine contract was changed. In `studio/forge/matrix.rs` each occupied row now
exposes one accessible group summary built from canonical draft truth:

- source, optional via, and destination identity;
- signed manual/effective depth plus stored route depth;
- whether a manual depth override is present;
- static draft destination range from `travel`, including physical units where
  the destination supports them, and the clear-lane lock instruction when the
  applied depth lane is active;
- the existing `forge-matrix-{slot}-travel` line now carries an explicit
  accessible label with the same range.

The summary is additive chrome; row editing continues through the existing
choice controls, signed-depth slider, remove button, and Add route transaction.
