# Rune whole-timeline TimeOp controller capability (S1-UI01 / U18 #148)

**Reason.** U18 #148 found no timeline time-edit entry point in Rune: clips,
effect/plugin/mix/macro/Forge automation, `org.rizzdaw.sections` cues/sections
and the loop were edited only by separate anchor or clip-local writers, each
producing its own history entry and refusing cross-anchor gestures. The UI
needs a validated, atomic whole-timeline insert/delete/duplicate capability
that shifts or trims every tracked timing anchor in one undo step while
preserving opaque CR-002 passthrough data. This draft records the additive
Rune controller contract. No frozen `rizz-core` public type, trait, command,
or serialized schema is changed.

**Old behaviour.** At `6bae058e` there was no `TimeOp`, `plan_time_op`,
`apply_time_op`, or whole-document timeline transform in `experimental/rune`.
Clip edits (`controller/arrange.rs`), loop edits (`controller/transport.rs`),
effect/plugin lanes (`controller/automation.rs`,
`controller/plugins/lanes.rs`), mix lanes (`controller/routing.rs`), rack
macro lanes (`controller/macro_lanes.rs`) and Matrix depth bars
(`controller/forge/matrix_depth.rs`) were independent single-anchor writers.
Automation writers rejected open gestures. Cues/sections
(`org.rizzdaw.sections`) had no Rune reader or writer and remained opaque in
`Document.passthrough`; the CLI style generator could write them. The test
probes in `controller/time_edit_tests.rs` used a test-local insert planner and
proved that one candidate could be committed through `audio.rebuild` plus one
`history.push`, but exposed no production API.

**New behaviour.** `experimental/rune/src/controller/time_edit.rs` adds:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeOp {
    Insert { at: i64, len: i64 },
    Delete { at: i64, len: i64 },
    Duplicate { start: i64, end: i64 },
}

impl TimeOp {
    pub fn label(self) -> &'static str; // "Insert bars" | "Delete bars" | "Duplicate section"
    pub fn validate(self) -> Result<(), String>;
}

#[derive(Debug)]
pub struct TimeOpPlan { /* opaque candidate + revision + no-op flag */ }

impl TimeOpPlan {
    pub fn op(&self) -> TimeOp;
    pub fn label(&self) -> &'static str;
    pub fn revision(&self) -> u64;
    pub fn is_noop(&self) -> bool;
}

impl DocumentController {
    pub fn plan_time_op(&self, op: TimeOp) -> anyhow::Result<TimeOpPlan>;
    pub fn apply_time_op(&mut self, op: TimeOp) -> anyhow::Result<()>;
}
```

`TimeOp` and `TimeOpPlan` are re-exported from `controller` (and therefore
from the Rune library). `plan_time_op` is read-only: it validates ranges and
the current project, builds one immutable `Arc<Document>` candidate, and
changes no audio, history, revision, extension mirror, or dirty state.
`apply_time_op` always plans from the current snapshot (a plan is not applied
against a different revision), rebuilds audio once, and pushes one labelled
history entry. A no-op succeeds through `audio.ensure_ready()` without
creating an undo entry and without clearing redo.

**Range validation.** `Insert`/`Delete` require `at >= 0`, `len > 0`, and
checked `at + len`; `Duplicate` requires `start >= 0` and `end > start`.

**Preflight / fail-closed checks.** Both planning and application reject:
newer-schema read-only projects; open undo gestures; pending plugin edits;
an active Forge print job; frozen tracks (`freeze::ensure_editable`);
track/clip locks (`locked`, `org.rizzdaw.locked` in embedded or loaded legacy
metadata, including non-boolean values); track or clip legacy-only metadata
keys missing from the embedded snapshot; clips carrying `org.rizzdaw.link`;
tracks or clips carrying comp/crossfade markers (`org.rizzdaw.comp.v1`,
`org.rizzdaw.crossfade.v1`); tracks carrying `org.rizzdaw.modulators` timing
windows; malformed or unsupported-version effect-lanes, mix v1/v2, macro-lanes
or forge-lanes banks; malformed/unknown-version/malformed-limit sections; and
Forge matrix-depth lane removal without the owning Forge instrument route.
All transformations use checked arithmetic and reject overflow.

**Transform semantics.**
- **Clips.** Inserts shift starts `>= at` by `+len`, leave clips ending `<= at`,
  and split clips crossing `at` at `at`: left keeps the clip ID and fade-in
  clamped to its length with fade-out cleared; right receives a fresh `ClipId`,
  start `at + len`, native-rate source offset advanced by
  `ConstantTempoMap(tempo, media.native_rate).ticks_to_samples(at - start)`,
  fade-in cleared and fade-out clamped. Deletes remove wholly covered clips
  (including at endpoints), shift clips starting `>= at + len` by `-len`, trim
  a single surviving boundary fragment in place preserving its ID, and split a
  clip spanning both boundaries into left (original ID) and right at `at`
  (fresh ID, offset advanced by native frames of the deleted prefix). Duplicate
  shifts clips starting `>= end` by `+len`, splits a clip crossing `end` at
  `end` (left keeps original ID, right gets a fresh ID shifted to `end + len`),
  and copies the intersection of each overlapping clip with `[start, end)` to
  a fresh ID at `+len` with copied media/gain/name/color/passthrough/recipe
  data and independently clamped fades. All fragments follow core split/trim
  fade and offset rules and preserve opaque clip passthrough. Resulting clips
  are sorted by start, IDs remain unique, media exists, fades fit, and clip
  end/source ranges satisfy the existing sample-range checks.
- **Automation.** Effect lanes (`org.rizzdaw.effect-lanes`, including plugin
  parameters and master lanes), mix v1/v2 lanes (`org.rizzdaw.mix` volume/pan/
  cutoff), rack macro lanes (`org.rizzdaw.rack-macro-lanes`) and Forge lanes
  (`org.rizzdaw.forge-lanes`, all targets and bindings) transform their points:
  Insert shifts `tick >= at` by `+len`; Delete removes ticks in `[at, at+len)`
  and shifts `tick >= at+len` by `-len`; Duplicate keeps in-range originals,
  inserts copies of in-range points at `+len` and shifts points `>= end` by
  `+len`, preserving strictly increasing order and point values/shapes. Lanes
  that become empty are dropped. Forge matrix-depth bindings are removed with
  the lane through the engine's `Lanes::set_depth` API; surviving bindings and
  version are preserved. Banks are revalidated through their owning engine
  `apply` methods. When rack macro lanes become empty, the embedded key is
  removed by `Lanes::apply` and the loaded `Extensions.tracks` mirror key is
  retired after successful engine admission so `for_save` cannot resurrect it;
  undo restores the full snapshot.
- **Cues/sections.** `org.rizzdaw.sections` is parsed with the exact strict
  schema (`version: 1`, `cues: [{label, color, start_ticks, end_ticks?}]`) and
  limits (up to 2048 cues, 1-64 character non-blank single-line label, 12
  palette colours, ticks `0..=3_840_000_000`, sections end after start,
  unique marker starts, non-overlapping sections), sorted canonically after a
  change. Insert shifts markers `>= at`, shifts sections starting `>= at`, and
  extends sections spanning `at`; Delete drops in-range markers and wholly
  covered sections, trims/closes or shifts crossing sections and shifts later
  anchors by `-len`; Duplicate copies in-range markers and the in-range
  intersection of sections to `+len`, splits sections crossing `end` at `end`
  and shifts anchors `>= end` by `+len`. The resulting sheet is revalidated;
  an all-deleted sheet remains as an explicit `{"version":1,"cues":[]}` so a
  legacy extension mirror cannot resurrect it. Other project extensions, root
  and project fields are preserved by value.
- **Loop.** Insert and Duplicate follow the documented end/start/span rules
  (`Insert`: end `<= at` unchanged, start `>= at` both shifted, else end
  extended; `Duplicate`: end `<= end` unchanged, start `>= end` both shifted,
  spanning loops extend end). Delete leaves loops ending `<= at`, shifts loops
  starting `>= at+len`, clears the range and sets `enabled = false` when fully
  covered, and otherwise clamps the surviving side(s), preserving `enabled`
  when a range remains. Loop end sample bounds match `check_loop_end`.
- **Opaque data.** Root, project, track, clip, media, device/plugin and unknown
  extension passthrough keys other than the managed keys above are preserved
  by value; untouched tracks/clips keep pointer-sharing where no transform
  applies. No notes/recipes are rewritten and fresh copies never introduce
  persistent links or comp/crossfade markers.

**Commit and atomicity.** Candidate building and all validation happen before
any controller mutation. On success `apply_time_op` calls
`self.audio.rebuild(&next)?` once; only after admission does it retire any
loaded macro mirror keys and then calls `self.history.push(op.label(),
next)` once. Any rejection, validation error, or rebuild failure leaves the
current document pointer, undo depth, redo stack and loaded extension mirrors
unchanged. Undo/redo restore exact snapshot pointers. Studio UI actions are
intentionally not added by this CR; they remain hidden until the controller API
is approved and verified.

**Affected crates and tasks.** `experimental/rune` only:
`src/controller/time_edit.rs` (new), `src/controller.rs` (module export),
`src/controller/time_edit_tests.rs` (probes updated to production API plus
delete/duplicate/no-op/preflight/mirror tests). Documentation:
`docs/changes/CR-draft-s1-u18-time-edit.md` and a status note in
`docs/rune/s1-u18-time-edit.md`. No changes to `rizz-core`, `rizz-dsp`,
`rizz-media`, `rizz-engine`, `rizz-audio-io`, `rizz-persist`, `rizz-plugin*`,
`rizz-ui`, workspace files, schemas, or UI actions. Task: S1-UI01/U18 #148;
requirements touched in behaviour: R-DOC-01, R-DOC-02, R-FILE-04, R-RT-01
(preserved; no audio-thread code changed).

**Compatibility impact.** Additive controller API in the non-frozen Rune
experiment; existing public `rizz-core` contracts, edit commands, undo labels,
serde shapes, `.rizz`/`.rizzpreset`/`.rizzpeaks` formats and schema versions
are unchanged. No persistence migration is needed. The operation changes only
in-memory document snapshots and produces ordinary v1 project JSON on save;
opaque field values are preserved (key order in a touched managed node may be
normalized by the existing engine `apply` writers). Fresh `ClipId`s are
generated for split right halves and duplicated clips as with existing clip
split/duplicate. No new dependencies or lockfile changes.

**Checks to rerun.** At minimum on the integrator/lead build slot:

```powershell
cargo fmt --check
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::time_edit_tests:: -- --test-threads=1
cargo clippy --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --all-targets -- -D warnings
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1
```

Persistence fault-injection tests (`cargo test -p rizz-persist --features
fault-injection`) are not strictly required because no persistence code/file
format changed, but the repository gate remains authoritative. The tests in
`time_edit_tests.rs` cover one-undo insert across clips/automation/cues/
sections/loop with save/reopen and opaque fields, rebuild-failure atomicity
with redo preservation, gesture rejection alongside existing writer checks,
anchored cues/unknown extensions after ordinary edits, delete splitting/
trimming/removal and reopen, duplicate copies/shift/undo and reopen, read-only
planning with no-op redo preservation, invalid ranges/newer-schema rejection,
and all-time delete clearing loop/clips and retiring a reopened macro bank.

**Status.** Draft — 2026-12-23, awaiting integrator review/approval on branch
`task/s1-ui01-u18-time-edit`.
