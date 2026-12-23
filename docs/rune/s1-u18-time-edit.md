# U18 #148 · timeline time edits in Rune

> Implementation update (2026-12-23): the production controller API
> (`TimeOp`, `TimeOpPlan`, `plan_time_op`, `apply_time_op`) now lives in
> `experimental/rune/src/controller/time_edit.rs`; the probes in
> `controller/time_edit_tests.rs` call that API and add delete/duplicate,
> no-op/preflight and mirror-retirement tests. The draft contract record is
> `docs/changes/CR-draft-s1-u18-time-edit.md`. The audit below is retained as
> the pre-implementation baseline. This subagent ran no Cargo build, test or
> clippy check; the lead owns the build slot.

Static capability audit at `6bae058e5e00c35759c3370ff4ca6301f095e856`,
branch `task/s1-ui01-u18-time-edit`. No compilation, Cargo build, test or
clippy run was made by this subagent (lead owns the build slot). Historical
reference `352bcc925` (`apps/rizzdaw/src/session/arrange/time.rs`, deferred
T-223) was read for scope only; no historical code was imported. Rune is not
Classic: its controller, data banks and history adapter differ.

## 1. Current entry point and measured gap

There is **no timeline time-edit entry point** in Rune at this base. Searching
`experimental/rune/src` finds no `TimeOp`, insert/delete time, section
duplicate, ripple timeline or project-extension editor. The closest existing
entry points are all single-anchor or clip-local:

| Surface | Current entry point | Scope and limit |
|---|---|---|
| Clips | `controller/arrange.rs:137-187,255-358,366-442,466-730` | One clip, or a selection moved together (`move_selection` stages lanes against the original snapshot). No split-and-shift range transform. |
| Loop / tempo | `controller/transport.rs:122-228` | `set_tempo`, `set_loop`, `shift_loop_pass`, `scale_loop_pass/from_end`. Loop edits are separate history entries. |
| Effect + plugin automation | `controller/automation.rs:128-353`, `controller/plugins/lanes.rs:267-303` | One validated lane point/range per call; both refuse an open gesture (`Finish the current gesture first`). Shares `org.rizzdaw.effect-lanes`. |
| Mix automation | `controller/routing.rs:224-297` | One volume/pan/filter lane point/range per call; `change_mix_points` refuses an open gesture and commits via `commit_routing`. |
| Rack macro automation | `controller/macro_lanes.rs:101-282` | One lane per call; refuses an open gesture; `store_macro_lane` also checks Forge prints. |
| Forge / Matrix automation | `controller/forge/matrix_depth.rs:22-230` | Bar-local depth edits only; points are absolute project ticks. Uses `org.rizzdaw.forge-lanes`. |
| Cues and sections | **No Rune API** | Schema exists only in Classic `crates/rizz-ui/src/model/sections.rs` (not a Rune dependency) and is written by `apps/rizzdaw-cli/src/style/song.rs:175-294`. Rune loads/saves it as opaque project passthrough. |
| MIDI notes | `controller/notes.rs:824-1600` | Clip-local note edits inside one clip (`org.rizzdaw.pattern`); not project-time edits. |
| History / persistence | `controller.rs:381-436`, `controller/project.rs:186-247` | One `EditCommand` through `edit`, or hand-built candidate through `audio.rebuild` + `history.push`. No generic batch/project-extension/document-edit controller method. |

Concrete measured/static gaps:

1. **No `TimeOp` type or controller method** (`preview_time_op` / `apply_time_op`
   or equivalent) in `experimental/rune/src/controller.rs` or any submodule.
2. **No atomic cross-anchor writer.** `History` is private to `controller`;
   `DocumentController::edit` accepts one `rizz_core::edit::EditCommand` and
   `fast_mix` only handles scalar mixer/parameter commands. Each automation
   writer builds a candidate and calls `audio.rebuild` + `history.push`, but
   only for its own lane. Effect, plugin, mix, macro, track/comp and plugin
   lanes explicitly reject open gestures; gestures only coalesce **successful**
   `history.push` calls and do not roll back a failed later member.
3. **No project-extension reader/writer or cue validator in Rune.** `rizz-ui`
   is not in `experimental/rune/Cargo.toml`. Rune has no `Cue`, `CueEdit`,
   section overlap check or palette/label bound logic.
4. **No automation transform helpers.** `rizz_engine` exposes typed
   read/apply for effect lanes, v2 mix, macro lanes and forge lanes, but none
   shifts/deletes/copies point ticks or removes emptied lanes for a time op.
5. **No UI action exposed** (per assignment). No menu, keymap, command,
   arrange panel or workspace action for insert/delete/duplicate time exists in
   `experimental/rune/src/studio/**`.

## 2. Anchor capability audit

Rune stores everything in the immutable `rizz_core::Document` snapshot
(`crates/rizz-core/src/document.rs:1283-1294`): clips in tracks, loop range and
enabled flag, tempo, master, media pool, and `Document::passthrough` (the CR-002
`DocumentData` envelope: `root`, `project`, `extensions`, `loop_`, schema
guard). Track and clip passthrough carry the remaining anchors as JSON. A
single `Arc<Document>` candidate can therefore hold a coherent transform, but
each opaque format has its own parser/validator and persistence hazards.

| Anchor | Storage | Existing Rune read/write | Missing for TimeOp |
|---|---|---|---|
| Clips | Core `Clip { start, length, source_offset (native frames), gain, fades, name, color, passthrough }` (`document.rs:763-960`); core split/trim math uses native media rate (`edit/mod.rs:722-807`) | `controller/arrange.rs`: move/trim/slip/split/duplicate/delete/paste/fade; lock/freeze/pair/link/source-offset checks (`:98-132,189-252,616-624`) | Slicing clips crossing insert/delete boundaries, shifting start `>=` boundary, fresh IDs/recipes for copies, overflow/sample-limit checks, preserving opaque clip passthrough and all clip invariants. Rune's placement policy also rejects pair/comp/crossfade tracks (`track_has_pairs`, `arrange.rs:127-132,212-219`), frozen tracks (`freeze::ensure_editable`, `crates/rizz-engine/src/freeze.rs:29-40`), locks, links and legacy-only clip metadata (`arrange.rs:197-210`); a TimeOp must decide/reject these explicitly. |
| Effect automation | Per-track `org.rizzdaw.effect-lanes` (`Lanes { version:1, master, lanes: Vec<Lane> }`, `rizz_engine::automation`, `crates/rizz-engine/src/automation.rs:16-123`); up to 64 lanes, 8/device, 4096 points/lane; includes builtin and plugin `Parameter` lanes; master lanes ride on a carrier track (`master: true`) | `controller/automation.rs`: `automation_lane`, `edit_automation`, `replace_automation_points`, `record_automation`, `monitor_automation`; `controller/plugins/lanes.rs`: plugin lane edit | Shift ticks on Insert; drop/trim points on Delete; copy in-range points and shift later points on Duplicate; drop lanes that become empty; preserve `master`, plugin identities, shapes/values, unknown tracks; reject malformed/unsupported `version` or malformed lane payloads rather than rewriting. |
| Mix automation | Per-track `org.rizzdaw.mix` (`mix::v2::Patch` `volume`/`pan`/`cutoff` `Point{tick, value}`; `crates/rizz-engine/src/mix.rs:12,214-234`); max 1024 points/lane; `v2::Patch::read` accepts legacy v1 via conversion and `apply` writes legacy v1 when the patch remains v1-compatible (`mix.rs:441-471`) | `controller/routing.rs`: `edit_mix_automation`, `replace_mix_points`; routing/duck/send/key edits share the same patch | Same point transform for all three lanes; preserve v2 routing/sends/duck/device keys/clap keys/position/unknown track fields; validate resulting patch through `Patch::validate_for`. |
| Rack macro automation | Per-track `org.rizzdaw.rack-macro-lanes` (`rack::macro_lanes::Lanes`; 8 lanes, 1..=4096 points, values `0..=1`, keys `rack.macro.1..8`; `crates/rizz-engine/src/rack/macro_lanes.rs:13-128`) | `controller/macro_lanes.rs`: `rack_macro_lane`, `edit_rack_macro_lane`, `replace_macro_points`, `clear_rack_macro_lane`, `commit_rack_macro_pass`; requires valid `MusicRack` and rejects locked/frozen/print-incompatible tracks | Point transform; `Lanes::apply` **removes the key** when the lane list becomes empty (`macro_lanes.rs:108-126`, validation requires non-empty points per lane), so the controller must also retire the loaded `Extensions.tracks` legacy mirror or a later save can resurrect the old bank (`controller/macro_lanes.rs:272-280`). |
| Forge / Matrix automation | Per-track `org.rizzdaw.forge-lanes` (`forge_node::lanes::Lanes`: v1/v2, target strings including `forge.matrix.N.depth`, bindings for v1 Matrix pairings, 1..=4096 points, ticks `0..=1_000_000_000`; `crates/rizz-engine/src/forge_node/lanes.rs:15-202`) | `controller/forge/matrix_depth.rs` edits Matrix depth bars only; studio reads lanes for Matrix/automation UI | Shift/delete/duplicate point ticks for **all** lanes and targets; preserve bindings and version; drop emptied lanes; validate bounds and 1e9 tick limit; Forge prints bind this bank into their render key (`forge_print.rs`), so print/live-midi editability must be checked before commit. |
| Modulators | Per-track `org.rizzdaw.modulators` (`modulators::Extension`, up to 8 slots; LFO has optional `depth_window { start_tick, end_tick }` project-time range, `crates/rizz-engine/src/modulators.rs:29,197-233`); Rune has no editor | Read-only through engine compile; only fixture JSON in Rune tests (`controller/fx.rs:449`, `studio/fx.rs:5235`) | No Rune transform/writer exists. Fail closed if the key is present (or define an approved depth-window transform) and preserve opaque data untouched. |
| Cues / sections | Project extension `org.rizzdaw.sections` inside `Document.passthrough` `{"extensions":{...}}`; schema in Classic `crates/rizz-ui/src/model/sections.rs`: `{version:1, cues:[{label,color,start_ticks,end_ticks?}]}`, point marker when `end_ticks` absent; limits 2048 cues, label 1..64 single-line, color `< 12`, ticks `0..=3_840_000_000`, sections non-overlapping with end > start, markers unique at start | **None in Rune**; Rune preserves it opaquely through `Document` clone/edit/undo and `save_copy`. CLI style generator writes it (`apps/rizzdaw-cli/src/style/song.rs:175-294`) | Parse/validate sheet (unknown version/malformed fail closed), transform both markers and sections, validate post-transform (overlap/duplicate/limit), update `DocumentData.extensions` in the same candidate, preserve all other extensions/root/project fields. Rune has no `rizz-ui` dep; either share a small model or implement the approved schema locally. Removal hazard: clearing the embedded key lets the loaded `Extensions.extensions` legacy map resurrect it on save via `merge` (`crates/rizz-persist/src/mapping/passthrough.rs:143`); write explicit `{"version":1,"cues":[]}` or clear the legacy mirror. |
| Loop | Core `Document.loop_range: Option<(Ticks,Ticks)>`, `loop_enabled` (`document.rs:1287-1288,1330-1395`); `EditCommand::SetLoop` (`edit/mod.rs:383-388`); Rune `set_loop` enforces sample-range limit (`transport.rs:9-16,214-228`) | `controller/transport.rs`: `set_loop`, shift/scale pass | Transform range for Insert/Delete/Duplicate; disable/clear when Delete removes the loop (`enabled` must become false if range is None; reject invalid); include in candidate before single push. |
| Tempo / time map | Single `TempoBpm` (`Document.tempo`), `ConstantTempoMap` used for tick/native-frame conversion; no tempo map/meter changes (`agent-capabilities.md:21`) | `controller/transport.rs:122-146`; clip offset math in core/engine | Time ops work in integer ticks at constant tempo; clip source offsets must convert tick delta via `ConstantTempoMap::new(doc.tempo(), media.native_rate())` (half-away rounding) as core split/trim does. No tempo-map transform exists or is proposed here. |
| Clip recipes / MIDI | Clip `passthrough` holds `org.rizzdaw.pattern` (MIDI/score), `org.rizzdaw.rack`, `org.rizzdaw.freeze`/`flow-freeze`, `org.rizzdaw.link`, comp/crossfade markers and opaque fields; live Forge/MIDI source offset is interpreted by engine (`rizz-engine/src/forge_score.rs:44,151-196`) | `arrange.rs` rejects links/comp pairs on membership; core split clones entire clip passthrough; notes API edits one clip | Preserve recipes/opaque fields on cut halves and copies; duplicate copies must get fresh clip IDs and copied passthrough/recipe state (matching controller duplicate/copy semantics, no persistent links or pair markers). Keep MIDI note ticks clip-local and let clip `source_offset`/start define time. |

### Persistence and history facts verified by source

- `DocumentController::save_copy` / `save_atomic` serialize the immutable
  `Document` plus `self.extensions` (`controller.rs:425-436`,
  `controller/project.rs:186-247`). `for_save` merges embedded track/clip/project
  passthrough with loaded legacy side maps; embedded keys win, but absent
  embedded keys can be filled by legacy side maps (`mapping/passthrough.rs:91-177`).
- `from_dto` puts unknown project root/project/extensions and track/clip fields
  into `Extensions` and `attach` embeds them in `Document` passthrough
  (`mapping.rs:433-537`, `mapping/passthrough.rs:289-335`). Unknown data is
  preserved across ordinary controller edits and undo/redo.
- `History::push` / `UndoStack::push` records one labelled snapshot entry;
  gestures coalesce pushes but do not stage a candidate transaction
  (`controller.rs:93-141`, `crates/rizz-core/src/undo.rs:96-208`).
  `restore` clones history, rebuilds audio, and only commits staged undo/redo
  after engine acceptance (`controller.rs:408-422`).
- Existing writer pattern is `let next = ...; self.audio.rebuild(&next)?;
  self.history.push(label, next.into());` (e.g. `automation.rs:313-353`,
  `routing.rs:76-89`, `macro_lanes.rs:227-282`). A failed rebuild leaves the
  document/history unchanged; do not push before `audio.rebuild`.
- `Extensions::detach_project_extension` exists (`mapping/passthrough.rs:62-85`)
  but Rune never calls it; project extension data remains embedded in
  `Document.passthrough` and in `self.extensions.extensions`.

## 3. Current-controller atomicity proof status

**Cannot prove production atomicity yet:** the entry point does not exist.
The existing gesture path is not a substitute:

- Clip moves and loop edits succeed inside `begin_gesture` and coalesce on
  `end_gesture`, but effect/plugin/mix/macro/track/comp writers reject an open
  gesture (`controller/automation.rs:147-150,193-199,243-250`;
  `routing.rs:278-282`; `macro_lanes.rs:114-117,146-153,170-174,202-209`;
  `tracks.rs:56-60`; `comp.rs:248-249`). A failed later step leaves the earlier
  push/engine rebuild in place until the gesture ends.
- Cues/sections have no Rune writer at all; project passthrough cannot be
  included in `edit`/gesture.
- `move_selection` is atomic for clips only because it stages all lanes against
  the original snapshot (`arrange.rs:301-339`, existing test
  `locked_second_member_rejects_entire_move`). That pattern is the template for
  a whole-document TimeOp candidate, not an existing timeline feature.

Test-only probes were added in
`experimental/rune/src/controller/time_edit_tests.rs` (module declared
`#[cfg(test)]` in `controller.rs`). The planner in that test file is explicitly
test-local and not a production API:

- `planned_insert_is_one_undo_across_clips_automation_cues_sections_loop_and_reopen`
  builds one candidate from the existing fixture (boundary-spanning clip with
  opaque clip/fade passthrough, track effect lanes, master effect lane, mix
  volume/pan lanes, macro lane, forge lane, sections + point markers in
  `org.rizzdaw.sections`, loop, opaque root/project/extension/clip/track
  fields), commits through `audio.rebuild` + `history.push`, asserts every
  anchor after commit, pointer-equal one-step undo, exact redo, and cold
  reopen comparison of every anchor plus opaque fields.
- `planned_insert_rebuild_failure_leaves_history_and_redo_untouched` injects an
  audio fault before the candidate commit and verifies document, undo depth and
  redo are untouched.
- `existing_controller_rejects_cross_anchor_gestures_and_keeps_partial_clip_move`
  demonstrates the current failure: clip move succeeds inside a gesture,
  automation/mix/macro edits are refused, loop and sections stay anchored, and
  ending the gesture records only the partial clip edit as one undo.
- `existing_edits_leave_cues_sections_and_unknown_extensions_anchored_and_persisted`
  verifies ordinary clip/loop/automation edits are three separate undo entries
  and that save/reopen preserves opaque cues/sections and unknown extensions
  unchanged (anchored, not shifted).

These tests were **written, not run**. Suggested commands for the build slot:

```sh
cargo test --locked --manifest-path experimental/rune/Cargo.toml \
  --features workspace-experimental,manifold-experimental --lib \
  controller::time_edit_tests:: -- --test-threads=1
```

## 4. Required TimeOp controller interface for Astra

Proposal only; no controller/engine/core contract was changed. Names are
negotiable, but the semantics and atomic commit boundary are required before
exposing any Studio actions.

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeOp {
    Insert { at: i64, len: i64 },
    Delete { at: i64, len: i64 },
    Duplicate { start: i64, end: i64 },
}

impl TimeOp {
    pub fn label(self) -> &'static str; // e.g. Insert bars / Delete bars / Duplicate section
    pub fn validate(self) -> Result<(), String>; // nonnegative, positive len, checked range
}

impl DocumentController {
    /// Read-only validation + candidate planning. No engine, history, revision
    /// or dirty state changes.
    pub fn plan_time_op(&self, op: TimeOp) -> Result<TimeOpPlan>;

    /// One validated candidate, one engine rebuild, one history entry.
    pub fn apply_time_op(&mut self, op: TimeOp) -> Result<()>;
}
```

`TimeOpPlan` can stay opaque (or expose only non-mutating counts/previews); if
it holds an `Arc<Document>` candidate it must not be applied against a changed
revision. `apply_time_op` must refuse if history is in a gesture, plugin
changes are pending, newer schema/read-only, or `audio.ensure_ready()`/engine
admission fails; it must never push before `audio.rebuild(&next)` succeeds. No
change/no-op must not create an undo entry and must preserve redo. A rejected
or failed op must preserve the exact current snapshot, undo depth, redo stack
and dirty state.

### Preflight and fail-closed checks

- Reject `extensions.newer_schema.is_some()`, open gestures, pending plugin
  changes, active Forge edit/print jobs where appropriate, and locked/frozen
  tracks (`ensure_editable`, `locked`/`org.rizzdaw.locked` on track and clip).
- Reject tracks/clips with legacy-only metadata not represented in the
  undoable snapshot (`self.extensions.tracks/clips` keys missing from
  passthrough), as existing arrange/automation writers do (`arrange.rs:197-210`,
  `automation.rs:99-106`), unless the TimeOp explicitly carries it.
- Reject linked clips (`org.rizzdaw.link`) and tracks with embedded or legacy
  comp/crossfade markers (`org.rizzdaw.comp.v1`, `org.rizzdaw.crossfade.v1`,
  `track_has_pairs`) unless an approved policy transforms pair identities;
  reject Forge print/immutable-source cases that cannot survive recompilation
  or that bind tempo/automation into a print.
- Parse and validate every automation bank present: effect lanes (`Lanes`),
  mix (`v2::Patch`), macro lanes (`macro_lanes::Lanes`), forge lanes
  (`forge_node::lanes::Lanes`). Malformed/unknown versions fail closed and
  leave data untouched. Fail closed on `org.rizzdaw.modulators` timing windows
  unless a transform is explicitly implemented/approved. Unknown project/track/
  clip passthrough keys must be preserved byte-for-value.
- Parse and validate `org.rizzdaw.sections` with the exact CR-002-compatible
  schema/limits; unknown version/malformed data fails closed. Transform markers
  and sections according to the op and revalidate limits/overlap/uniqueness.
- Preserve all existing clip invariants: `length > 0`, `start >= 0`,
  `source_offset >= 0`, `fade_in + fade_out <= length`, sorted clips, valid
  media, tick→native-frame offset conversion at native media rate, and the
  sample-range/end checks currently in `check_end`/`check_offset`
  (`arrange.rs:225-252`). Checked arithmetic everywhere; reject overflow.

### Transform requirements by op

- **Clips**
  - `Insert { at, len }`: clips ending `<= at` stay; clips starting `>= at`
    shift `start += len`; clips crossing `at` split at `at` (left keeps ID and
    fade-in, right gets fresh ID, source offset advances by
    `ConstantTempoMap::new(doc.tempo(), media.native_rate()).ticks_to_samples(at - start)`,
    right keeps fade-out clamped, both preserve gain/name/color/recipe/
    passthrough; fades clamped exactly like core split).
  - `Delete { at, len }`: remove clips wholly inside `[at, at+len)`; clips
    crossing either boundary are sliced (left keeps ID; right or surviving
    side gets deterministic ID per policy, source offset advanced by native
    frames for the trimmed prefix, fades clamped); clips starting `>= at+len`
    shift `start -= len`; validate each resulting clip and ID uniqueness.
  - `Duplicate { start, end }` (insert copy of `[start,end)` at `end`): shift
    clips/portions starting `>= end` by `len = end-start`; copy the portion
    overlapping `[start,end)` to fresh clip IDs at `+len` with copied recipe/
    passthrough and independent fades/offsets; handle clips crossing `start`
    and `end` by slicing according to the approved boundary policy; reject
    links/pair markers that cannot be duplicated safely. Preserve originals.
- **Automation points** (`effect-lanes` incl. plugin + master, `mix` volume/
  pan/cutoff, `rack-macro-lanes`, `forge-lanes`): Insert shifts `tick >= at` by
  `+len`; Delete removes points in `[at, at+len)` and shifts `tick >= at+len`
  by `-len`; Duplicate keeps in-range originals, inserts copies of points in
  `[start,end)` at `+len`, and shifts points `>= end` by `+len`; keep point
  shape/value and order strictly increasing; remove lanes whose point list
  becomes empty (and retire legacy side-map mirrors for keys removed by the
  owning `apply`, especially macro lanes). Revalidate all banks.
- **Cues/sections**: Insert shifts markers `>= at` by `+len`, moves sections
  starting `>= at` by `+len`, extends sections spanning `at` (`end += len`);
  Delete removes markers inside `[at, at+len)` and drops wholly covered
  sections, trims/shift-crossing sections and shifts anchors `>= at+len` by
  `-len`; Duplicate copies in-range markers/sections shifted `+len` and shifts
  anchors `>= end` by `+len` (sections crossing `end`/`start` handled by one
  approved boundary rule); revalidate no overlap/duplicate markers/limits.
- **Loop**: Insert: end `<= at` unchanged; start `>= at` both `+len`; else end
  `+= len`. Delete: end `<= at` unchanged; start `>= at+len` both `-len`;
  fully covered -> clear range and force `enabled = false`; partial overlaps
  clamp to surviving side(s) as above. Duplicate: loop end `<= end` unchanged;
  loop start `>= end` both `+len`; loop spanning `end` extends end `+len`.
- **Recipes / MIDI / opaque data**: split/duplicate clip passthrough exactly
  follows core clone/duplicate rules (fresh IDs, no persistent link/comp
  markers); preserve all other unknown object fields and key order-neutral
  values; update only managed keys.

### Commit and persistence rules

1. Build one `Arc<Document>` candidate from the current project without
   mutating `self.history` or engine.
2. Update embedded project/track/clip passthrough in that candidate; when a
   managed key is removed from embedded data, also remove/supersede the loaded
   legacy mirror (`self.extensions.extensions/tracks/clips`) or write an
   explicit empty form so `for_save` cannot merge stale data back. Mutating
   `self.extensions` is only allowed after successful engine admission (see
   `macro_lanes.rs:272-280`).
3. Validate resulting document/graph (`validate` diagnostics and
   `validate_graph` where routing changed); run `self.audio.rebuild(&next)?`
   before touching history.
4. Push exactly once: `self.history.push(op.label(), next)`. Do not use a
   multi-push gesture; do not push on failure/equal candidate. Revision
   advances through `History::push` and undo/redo restore exact snapshots.
5. Studio UI actions remain hidden/absent until this controller API is approved,
   implemented, and verified (including cold reopen and rendered timing).

## 5. Files and checks

Changed in this branch:

- `experimental/rune/src/controller/time_edit_tests.rs` (new, test-only
  capability/planning probes).
- `experimental/rune/src/controller.rs` (`#[cfg(test)] mod time_edit_tests;`).
- `docs/rune/s1-u18-time-edit.md` (this audit/interface note).

Checks actually run: `rustfmt --edition 2024 --check` on the two Rust files
(pass after formatting). Not run: Cargo build/test/clippy, engine tests, GPU or
any runtime studio checks. No production controller/engine/core or UI code was
modified; no push or GitHub posts.
