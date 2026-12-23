# S1 U22 · Forge grouped Matrix inspection and paired depth (#107)

Base: `6bae058e5e00c35759c3370ff4ca6301f095e856` (`task/s1-ui01-u22-matrix-inspect`).
Static source audit only; no build or test was run in this worktree.

## Current entry point

Ordinary Rune Studio opens the Forge Matrix page through
`experimental/rune/src/studio/forge/editor.rs`:

- `Page::Matrix` content: `editor.rs:1067-1069` calls
  `matrix::view(s, &e.draft, t, bw, bh, ready, &dock)`.
- `Page::Matrix` height: `editor.rs:1023-1027` reserves
  `matrix::required_height(&e.draft, width - 16.)`.
- Live Matrix surface: `experimental/rune/src/studio/forge/matrix.rs:449-694`.
  Rows come from the shared
  `rizz_vm::forge::matrix::matrix_section_view(draft, w, height)`
  (`crates/rizz-vm/src/forge/matrix.rs:504-593`) in canonical matrix-slot order.
  Each row shows source/via/destination choices, the signed-depth slider,
  Remove, the static `travel` bounds, and the stored/manual depth line.
  `changes.rs` only reveals/restores changed controls; `editor.rs:630-643`
  prints stored route differences in loaded-patch Compare.

## Measured gap at this base

- **Grouped destination inspection is absent.** There is no
  `matrix_inspection` module, no `matrix_destination_inspection_view`,
  destination grouping, read-only inspection section, or jump-to-row control
  anywhere under `experimental/rune/src/studio`. The Matrix page lists only
  slot-ordered editable rows, so two routes on one destination are separated by
  intervening slots and there is no read-only map from occupied destination to
  canonical rows.
- **Paired depth presentation is partial at this base.** The visible
  `matrix.rs:620-621` line already says `Stored {base} · {summary}` (where
  `summary` is `Manual {override-or-fallback}` plus lane wording when a depth
  lane is active), and the slider help says the manual value overrides stored
  depth. But there is no coherent row-group accessibility label, no explicit
  stored-vs-override presence note, and no read-only per-slot pair text. The
  static range line has no accessible label.
- Current `crates/rizz-vm/src/forge/compare.rs` has only `DraftCompare`; no
  slot-grouped effective matrix route diff is present either. That is an
  adjacent compare capability, not grouped destination inspection.
- `plugins/` is absent from this tree, so historical Forge VST3 mounts cannot be
  reused or run here.

## Historical references found

Searched all local refs and paths:

| Commit(s) | Historical behavior | Where it lived | Current base |
|---|---|---|---|
| `257b40e6`, `ebd09a2f`, `c284c6bf`, `26d22a01` | Read-only destination-grouped inspection (`Inspect by destination`), canonical row jump targets, removal focus recovery, matrix search | VM `crates/rizz-vm/src/forge/matrix_inspection.rs`, `crates/rizz-ui/src/views/forge/modulation.rs`, `plugins/forge-vst3/src/editor.rs` | Absent from tree (`matrix_inspection.rs` not present; `rizz-vm/src/forge.rs` exports only `matrix`, `modulation`, etc.) |
| `e3b2387e`, `57e86870` | Paired preset-vs-override depth presentation (`MatrixDepthPairView` / `matrix_depth_pair_view`): stored/preset depth, explicit override depth, effective source, empty slot; mounted into VST3 read-only occupancy rows | VM `matrix_inspection.rs`; `plugins/forge-vst3/src/editor.rs` | Helper absent; `plugins/forge-vst3` is absent. Visible stored/manual line and slider copy exist in `forge/matrix.rs`, expanded by U06. |
| `e04c62b0`, `867d741d`, `3afa41f2`, `f74c104c` | Slot occupancy summary, via-depth/source visibility, velocity routing visibility (adjacent inspection contracts) | VM `matrix_inspection.rs`, VST3 editor | Absent; out of scope for this row except as follow-up receipts. |
| `29f40a8a` | Filterable slot-grouped effective matrix route diff | VM `compare.rs` | Absent; current Compare prints stored route lines in `changes.rs`/`editor.rs`. Out of scope for this row. |
| `f347bfb9`, `3aa33183`, `c660d1d5`, `bb4f877f` | Live Rune Studio Matrix: physical travel, compact choice geometry, signed manual vs lane, changed-route compare/reveal/restore | `experimental/rune/src/studio/forge/matrix.rs`, `changes.rs`, `restore.rs` | Present at base. |

The final historical `origin/task/forge-shared-ui` `matrix_inspection.rs`
also combines search, occupancy, removal focus recovery, source/velocity
visibility and via-depth presentation. This row recovers only the two named
display behaviors; it does not copy that file or change VM/engine/controller
contracts.

## Comparison with U06 (`task/s1-ui01-u06-mod-routes`, `9a15c1cd`)

U06 is unmerged and based on `afa702af`; its diff touches only
`docs/rune/s1-u06-mod-routes.md`, `studio/forge/matrix.rs` (+293/-1),
`studio/forge/matrix/automation.rs` (+13) and `studio/workspace_ui/mod_routes.rs`
(+12). It adds one accessible group label per occupied Matrix row
(`forge-matrix-row-{slot}`) and an accessible label for the travel line:

- U06 row summary includes canonical source/via/destination, `Manual`/effective
  signed depth, `Stored` route depth, static draft range with units, and an
  override note (`Manual depth override is present.`, or
  `Stored route depth remains the non-lane fallback.` when a lane is active, or
  `Stored route depth applies until edited.`). `9a15c1cd` also makes lane rows
  state that the lane replaces manual depth during playback.
- Therefore **paired depth presentation is already covered by U06 for rows**:
  `Stored` + `Manual`/effective pair, explicit override presence, lane-aware
  fallback and accessible text are present. Base only showed the visible pair
  without the row-group label or override note. No second row-summary UI should
  be added in `forge/matrix.rs`.
- U06 does **not** add destination grouping, destination order, read-only
  inspection entries, or jump targets. **Grouped destination inspection is
  still missing after U06**, so it is recovered here in a new additive module
  built only from `Draft` and `matrix_section_view` rows.
- U06's files are disjoint from this row's files
  (`forge.rs`, `editor.rs`, new `forge/matrix_inspect.rs`, this doc), avoiding
  `forge/matrix.rs` merge conflicts. The new inspection entries also present
  stored/manual pair wording from canonical `MatrixRouteRowView` data so the
  grouped view remains truthful on base and after U06; U06 remains the
  canonical row summary.

## Delivered behavior

`df466108` adds only an additive Rune Studio module and mount:

- `experimental/rune/src/studio/forge/matrix_inspect.rs` (new): builds a
  read-only `DestinationInspection` from `Draft` through
  `matrix_section_view`. Occupied rows are grouped under canonical
  `destinations()` order; entries remain in canonical matrix-slot/row order and
  carry the exact `forge-matrix-{slot}-source` focus key for jump-to-row.
  Each entry states stored route depth versus explicit manual override (using
  `base_depth`, `depth.physical_value` and `depth.depth_overridden` from the
  canonical row view, including a physical zero override); visible text, group
  label, entry label/help and jump label expose that truth. Jump controls only
  call `dock::focus`/`scroll_into_view`; they never mutate the draft.
- `experimental/rune/src/studio/forge.rs`: declares `matrix_inspect`.
- `experimental/rune/src/studio/forge/editor.rs`: reserves
  `matrix_inspect::required_height` plus `PAGE_GAP` in the Matrix page height
  and appends `matrix_inspect::view(&e.draft, t, bw, ready, &dock)` below the
  unchanged `matrix::view(...)` (`forge-matrix-page` key preserved). When there
  are no occupied routes the view renders a zero-height container with no
  keyed elements; when
  `matrix_section_view` rejects the draft it shows one read-only unavailable
  line.

No DSP, ParamBlock, mapping, automation lane, persistence, schema, plugin,
engine or controller contract changed. `forge/matrix.rs` and
`forge/matrix/automation.rs` were not edited, so U06's row-summary changes
remain conflict-free and authoritative for row summaries.

Tests written in `matrix_inspect.rs` (not executed in this worktree):

- `destination_inspection_groups_by_canonical_destination_without_mutating_draft`
- `empty_draft_has_no_inspection_groups_or_height`
- `depth_pair_reports_stored_override_and_zero_override_precedence`
- `mounted_destination_inspection_reads_canonical_rows_and_jumps_without_edits`

## Checks

- Static inspection only: `git status`, `git show`/`git diff`,
  `git diff 6bae058e...origin/task/s1-ui01-u06-mod-routes --stat` and
  `rustfmt --edition 2024 --check` on changed Rust files (passed; no cargo
  build/test/clippy in this worktree because lead owns the build slot).
- U06 branch head checked read-only at `9a15c1cd`; its files
  (`studio/forge/matrix.rs`, `studio/forge/matrix/automation.rs`,
  `studio/workspace_ui/mod_routes.rs`, `docs/rune/s1-u06-mod-routes.md`) are
  disjoint from this row's files.
- Not verified: compilation, unit/UI runtime tests, accessible tree output on a
  real build, and interaction on Windows. These remain for lead replay after
  both this branch and U06 are integrated.
