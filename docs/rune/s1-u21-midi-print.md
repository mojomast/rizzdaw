# U21 #107 — K5 track MIDI effects and linked reprint vs current Rune

Authorized base: `6bae058e5e00c35759c3370ff4ca6301f095e856` (branch
`task/s1-ui01-u21-midi-print`). Issue #107, subagent UI01-K5.

Scope: a read-only source audit of the historical K5 reference
(`task/091x-k5-print` `314efdd534da37bb92917341c0c29fc3e0572bc3`, 20 commits
on base `800e9fbf20a73d8aadee2c6e47810e0ecf88c982`) against the current Rune
live/print/reprint/freeze paths, plus the U01 Pattern arp lane on
`task/s1-ui01-u01-arp` (`606cdfd0`). K5 is a Classic-lineage support/reference
branch: it is not merged here (merge base with this base is `800e9fbf`), and it
touches **zero** files under `experimental/`. Nothing from it was imported.
No cargo build/test/clippy was run (lead owns the build slot). One isolated
characterization test was added and is **not run or compiled** here.

## 1. Current entry point and measured gap

### Current entry points

| Flow | Entry point in current Rune (`6bae058e`) | What it does today |
|---|---|---|
| Live Forge MIDI (`org.rizzdaw.live-midi: 1`) | `experimental/rune/src/controller/forge.rs:629` `start_forge_edit` -> `controller/forge/live.rs:313` `commit_live_named`; engine `crates/rizz-engine/src/forge_score.rs:361` `compile_live_midi` -> `forge_print.rs:120` `BoundSource::live_midi` -> `ForgeNode` | Edits commit synchronously and rebuild; notes are compiled once from clip patterns with no track effect pass. |
| Legacy/saved Forge print | `controller/forge.rs:499` `render_forge`, `PrintInput::{Assignment,Midi,Reprint { old, patch }}` at `:476`; `controller/forge/retained.rs:190` `stage`; `apps/rizzdaw-cli/src/forge/reprint.rs` `forge::reprint::RecipeScore::read/plan/stage`; engine `forge_print.rs:435-476` `PrintPlan::prepare` and `forge_score.rs:497-529` `Schedule::add` | Worker renders one compatibility WAV, embeds the CR-014 score, publishes on poll. Render key covers score, inputs, tempo and rate only. |
| Printed MIDI edit | `controller/forge/retained.rs:116` `start_forge_midi_edit` + `PrintInput::Midi` -> `retained::stage` | Re-renders the print from edited embedded patterns; refuses linked clips (`retained.rs:19`). |
| Native synth freeze | `controller/freeze.rs:179` `change_freeze` / `:171` `freeze_track`; engine `crates/rizz-engine/src/freeze.rs:136` `render_native`, `:174` `thaw` | Renders each pattern clip independently to its own WAV. Refuses `org.rizzdaw.link`, Forge/live MIDI, comps/crossfades, locks and non-neutral racks (`controller/freeze.rs:25-56`). |
| U01 Pattern arp lane (parallel branch `task/s1-ui01-u01-arp` `606cdfd0`) | `studio/pattern_panel.rs:221` `build_arp_model`, `:493` `impl ArpLaneHost`, `:512` `emit_arp_lane`, `:920` `commit`; `studio/workspace_ui/patterns.rs:175` reducer; `controller/manifold/pattern.rs:95` `Rhythm::notes_for`, `:151` `preview_append`, `:43` `Take::commit` -> `controller/notes.rs:1582` `record_midi` | A draft Euclidean rhythm + per-step pitch offsets, baked into concrete notes on Commit. `ArpLaneModel` has `gates_supported: false` and `offsets_supported` only; `preview_append`/`Take::commit` never read an `org.rizzdaw.midi-fx` track chain and do not apply plan-time MIDI FX or reprint keys. No live/print/reprint job. |

### Measured gap

* A search over the whole working tree (`experimental/`, `crates/`, `apps/`) for
  `org.rizzdaw.midi-fx`, `midi_fx`, `MidiFx` and `MIDI FX` returns **no code
  hits** (only `docs/next-level/k-compose.md`, `docs/next-level/dispatch.json`
  and `docs/rune/wsp2-remote-audit.tsv`). There is no
  `crates/rizz-engine/src/midi_fx/`, no
  `crates/rizz-persist/src/project/midi_fx_bounds.rs`, and no `midi_fx` export
  in `crates/rizz-engine/src/lib.rs`.
* Historic K5 reference diff `800e9fbf..314efdd5`: **25 files, +2483/-86, 20
  commits** (4 new engine files in `midi_fx/`: `mod.rs` 300 lines,
  `resolved.rs` 61, `transform.rs` 270, `tests.rs` 455; 9 modified engine
  files; 3 engine test files; 1 new persist module + 1 new persist wire test
  + 3 modified persist files; 2 CLI files; 2 Classic app files). **0** files
  under `experimental/`.
* K5's specification (`docs/next-level/k-compose.md:77-95`) requires plan
  compile-time note-list transforms, the `org.rizzdaw.midi-fx` v1 track
  extension (max 8 effects), six effect kinds, and applicability to Forge,
  Inspire and hosted instruments.
* Current engine note compilation has no transform parameter at any of the
  shared entry points: `SynthBudget::parse` (`crates/rizz-engine/src/synth.rs:84`),
  `SynthBudget::compile` (`:160`), `forge_score::Schedule::add` (`forge_score.rs:520`),
  `instrument::Score::pattern` (`instrument.rs:111`), `freeze::render_native`
  (`freeze.rs:136`) / `thaw` (`:174`), `forge_print::PrintPlan::prepare`
  (`forge_print.rs:435-476`) and `music_rack::expand` (`music_rack.rs:277`).
  `forge::reprint::RecipeScore::read` (`apps/rizzdaw-cli/src/forge/reprint.rs:21-53`)
  preflights the saved slot directly without an owner-extension shadow.
* Persistence treats unknown track keys as opaque extras (`crates/rizz-persist/src/dto.rs:7,142-169`),
  so a K5-authored `org.rizzdaw.midi-fx` record is decoded, preserved and
  written back, but is **not interpreted** and has **no raw-wire admission
  guard** (no duplicate-key, 16 KiB, version or collection-bound checks in the
  current `score_bounds.rs`). The result in Rune today is silent dry playback,
  a dry print/reprint, and a dry freeze for a project whose K5 record asks for
  a chord/arp/scale/ratchet/velocity/humanize chain.
* The U01 arp lane is not a track MIDI effect. It is a Pattern-draft pitch
  offset column whose values are copied into committed note keys
  (`controller/manifold/pattern.rs:127-131`). It has one global gate, no
  swing-per-step, no arpeggiator over held notes, no chord/scale/ratchet/
  velocity/humanize effects, no plan-time transform and no reprint key.
  `record_midi` only edits an in-place starter when
  `forge::live_midi(track)` (`controller/notes.rs:1607`), and `place_phrase`
  rejects every non-live Forge print (`notes.rs:1702-1706`), so Pattern commit
  never enters the printed/reprint path.

## 2. Historical K5 behaviour (at `314efdd5`)

### Track MIDI effect model

* `crates/rizz-engine/src/midi_fx/mod.rs:17-21`: `KEY = "org.rizzdaw.midi-fx"`,
  `MAX_EFFECTS = 8`, `MAX_NOTES = 4096`, `MAX_BYTES = 16 KiB`.
* `mod.rs:35-90`: `Mode::{Up,Down,UpDown,Random,Chord,AsPlayed}`,
  `Curve::{Linear,Soft,Hard}` and `Effect::{Arp{mode,division,gate,swing,octaves,seed}, Chord{intervals}, Scale{}, Ratchet{division,count,ramp}, Velocity{curve,min,max,random,seed}, Humanize{timing,velocity,seed}}`.
* `mod.rs:102-139` validation: arp gate 1–100, swing ≤ 60, octaves 1–4; chord
  1–12 non-zero distinct intervals; ratchet count 1–32, ramp −126..126;
  velocity 1 ≤ min ≤ max ≤ 127, random ≤ 126; humanize timing ≤ 960, velocity
  ≤ 126. Divisions come from `modulators::division` (`1/16`, `1/8T`, etc.).
* `mod.rs:146-300`: validated `Chain`; strict `Wire { version: 1, effects }`
  with `deny_unknown_fields`; `decode` bounds raw bytes, checks named `effects`
  and collection limits before decoding; `from_value` bounds compact bytes;
  `read(track)` reads only the track's passthrough record; `apply(track)`
  preserves unrelated fields, an explicit empty chain clears the rack, and
  unknown versions / ambiguous raw records are rejected rather than
  overwritten. `transform` borrows the input unchanged for an empty chain,
  validates notes/length/project key, sorts by start and applies stages in
  order.
* `midi_fx/transform.rs`: deterministic SplitMix64 draws (`:6-16`); `stage`
  counts emitted notes and rejects > 4096 at every stage before allocating
  (`:53-77`); isolated implementations for Scale, Chord (raw or project-degree
  transpose), Velocity, Humanize, Ratchet and Arp (`:79-175`); Arp groups
  connected overlapping notes into a shared clock, supports swing, gate,
  1–4 octaves and a 128-held-note limit (`:177-269`).
* `midi_fx/resolved.rs:8-60`: `Resolved::read(doc, track)` resolves the project
  key only when a Chord/Scale effect participates (a key change must not
  invalidate a velocity print), rejects Scale with no key, exposes
  `active()`, `print_inputs()` (only for an active chain) and `transform`.

### Live / print / reprint wiring in K5

* `crates/rizz-engine/src/plan.rs:966-975` reads `Resolved` per track and
  reports a `Validation` error for bad chains; `:1006` passes it to Forge
  `read_indexed`; `:1066` passes it to `schedule_clip`; `:1555-1560` refuses
  the dry compatibility fallback when an active chain fails to compile.
* `crates/rizz-engine/src/synth.rs:149-190` `SynthBudget::parse(..., fx)`
  expands the complete untrimmed pattern once before tick-to-frame rounding
  and trim; `Pattern` carries `cost` (max encoded/emitted) and
  `same_native_schedule` (`:45-52`); `compile` charges `cost` against the
  65,536-note plan budget (`:197-230`).
* `crates/rizz-engine/src/instrument.rs:111-125` applies the same expansion
  to hosted-instrument patterns and charges `pattern.cost`.
* `crates/rizz-engine/src/music_rack.rs:306,353`: reads the chain and applies
  it to every rack lane copy so layered racks stay consistent.
* `crates/rizz-engine/src/forge_score.rs:146-215,290-302`: Forge score
  compilation reads the owner chain, charges pre-trim expansion as
  `plan_cost`, and keys prepared results on whether the chain is active.
* `crates/rizz-engine/src/forge_print.rs:306-310,353-386`: print preflight
  resolves the saved owner's chain through a checked shadow (rejecting
  multiple Forge owners), and `PrintPlan::prepare` adds `midiFx` to
  `key_data` only when the chain is active, preserving the no-FX key.
* `crates/rizz-engine/src/freeze.rs:68-99,101-162,149-167`: `ensure_linked_print`
  compares complete native schedules (with FX) across linked clips;
  `render_with_fx` and `thaw_with_fx` use the same chain as live playback.
* `crates/rizz-engine/src/analysis/review/notes.rs:150,166` and
  `apps/rizzydaw-cli/src/forge/reprint.rs` (`RecipeScore::read` now calls
  `saved.plan(...)` with the checked owner shadow) complete the worker paths.

### Linked freeze / reprint in K5 (`apps/rizzdaw/src/media/freeze.rs`)

* `group(clip)` (`:11`) reads `org.rizzdaw.link`; `check_links` (`:41-82`)
  runs on the freeze worker **before the first file write**. For every active
  link group it refuses mixed MIDI/audio copies ("Unlink MIDI copies from
  ordinary audio before freezing this track."), refuses differing pattern
  recipes ("Linked MIDI patterns differ. Unlink them before freezing this
  track."), then calls `ensure_linked_print` (`:79`).
* `ensure_linked_print` (`crates/rizz-engine/src/freeze.rs:68-99`) compares
  each linked clip's complete native schedule at its own timeline anchor
  (including MIDI FX expansion); if the schedules differ it refuses with
  "Linked MIDI copies need different audio. Unlink them before freezing this
  track." before any render or publication. The frozen test example is two
  three-bar copies at 140 BPM whose 1/16 ratchet attack rounds to 5,143 frames
  vs 5,142 frames when the peer moved 19,200 ticks.
* `Media::freeze_track` (`:94-185`) renders once per link group with
  `render_with_fx` and shares one new `MediaRef` across group members; if the
  existing beat-matched backing hash still matches it reuses it and records it
  in the `linked` cache; a substituted file fails hash verification and is
  re-rendered fresh without touching the substitute. `thaw` (`:208-216`) uses
  `thaw_with_fx` and never splits a link.
* `RecipeScore::read` (`apps/rizzydaw-cli` at K5) uses `saved.plan(host, doc, slot)`
  so the saved owner's chain is resolved in the print shadow during preflight;
  a chain changed with the same note count/span (e.g. chord interval 7 -> 4)
  or added to a saved dry print is rejected as "Stale Forge score"; a valid
  reprint preserves overlapping source clips and offsets.

## 3. Comparison summary

| Behaviour | K5 reference (`314efdd5`, Classic) | Current Rune (`6bae058e`) + U01 |
|---|---|---|
| Track MIDI effects (Arp/Chord/Scale/Ratchet/Velocity/Humanize) | `org.rizzdaw.midi-fx` v1, up to 8, compile-time before placement/trim, 6 types, deterministic seeds | Absent; key is opaque passthrough. U01 arp pitch lane is a static Pattern draft only. |
| Live playback | Every instrument path (Forge live/print, Inspire/rack, hosted plugin, analysis) applies `Resolved` | `compile_live_midi`/`SynthBudget::parse`/`Score::pattern`/`MusicRack` never read it; plays written notes only |
| Forge print/reprint parity | `PrintPlan::prepare` includes `midiFx` in render key when active; `RecipeScore` resolves owner chain; stale chain refuses | Render key has no `midiFx`; `RecipeScore::read` preflights saved slot directly; chain ignored and never stale |
| Native freeze | `render_with_fx`/`thaw_with_fx`; shared schedule preflight | `freeze::render_native`/`thaw` ignore chain; each clip rendered separately |
| Linked clips | Create/group/refuse incompatible schedules; freeze shares one verified WAV per matching group; re-freeze reuses hash-verified backing | No linked create/unlink controller; `duplicate_clip` (`arrange.rs:662`) makes independent clips; loaded `org.rizzdaw.link` clips are refused for note edit, freeze, Forge MIDI edit/reprint, track change and split/duplicate/delete, as well as comps/crossfades |
| Persist admission | `midi_fx_bounds.rs` rejects ambiguous/over-16 KiB records and bounds compact/pretty saves; wire tests | No bounds module; unknown track extensions round-trip as extras (`dto.rs:142-169`); no admission guard |
| U01 Pattern arp lane | n/a | Draft offsets (`PatternAction::SetArp` -> `SetArpStep` -> `Rhythm::notes_for` keys); commit writes concrete notes; live Forge rebuilds synchronously, printed Forge refuses Pattern commit; no MIDI FX/reprint link |

### MIDI evidence (static trace; no execution)

A concrete K5 chain `{"version":1,"effects":[{"type":"chord","intervals":[7]}]}`
on a track with one C4 (60) note:

* In K5 live planning, `plan.rs:966` resolves the chain and
  `synth.rs:149-190` turns the note list into `[60, 67]` before placement;
  the same `Resolved` feeds Forge prints, freeze and reprint key, so live,
  print and reprint agree and a later interval change `[4]` (still two notes,
  same span) produces "Stale Forge score" until reprinted.
* In current Rune, the same project opens with the field preserved
  (`dto.rs` extras), `forge_midi_sources`/`midi_grid` still returns the single
  note 60, `PrintPlan::prepare` hashes the same key as without the field, and
  `freeze_track` renders the dry note. The added test asserts the Rune half
  without executing audio.

For linked copies, K5's own evidence file is
`apps/rizzdaw/src/studio/tests/freeze.rs` at K5: it checks identical stereo
windows across both placements (frame 576,000, 246,857 frames each), refusal
of the 19,200-tick shifted peer before the `Prints` directory exists, thaw /
refreeze sharing one backing, and rejection of a substituted WAV during reuse.
Current Rune has no equivalent path because `controller/freeze.rs:25-56`
rejects any `org.rizzdaw.link` clip outright (existing regression
`controller::freeze::tests::refusal_or_partial_render_leaves_no_files_or_edits`,
not re-run here).

## 4. Boundaries, missing capabilities and ownership

* **Engine/plan work is Astra/RE2**, per the register and issue boundary:
  adding a bounded `midi_fx` module, threading a resolved chain through
  `SynthBudget::parse`, `compile_live_midi`/`BoundSource::live_midi`,
  `forge_score`/`forge_print` render key, `RecipeScore`, `instrument`,
  `music_rack`, `plan` and `freeze` (including linked schedule preflight).
  No public contract, DSP semantics or RT callback change is needed; the
  transform is plan-compile/worker-only, matching K5's design.
* **Persistence admission (`midi_fx_bounds`) belongs to Astra** (schema/wire
  ownership). Until then Rune can open K5 projects but plays them dry and
  accepts malformed/over-budget MIDI FX records as opaque extras. A short-term
  refusal/read-only guard would need Astra's decision; not added here.
* **Rune MIDI FX editor and linked freeze/reprint commands belong to
  PRODUCER/Astra** (`controller`/`studio` local modules). This task did not
  change `controller/manifold/pattern.rs`, `pattern_panel.rs`, U01's branch or
  any shared workspace/history/save wiring. P8 (`pattern_panel` stale/printed
  targets) overlaps Pattern target admission and must stay separate.
* **U01 boundary**: do not duplicate or alter the Pattern arp pitch lane. It
  is a destructive generator/editor for new MIDI takes, not a substitute for
  K5's track effects; per-step gate remains an explicit separate extension
  (see `docs/notes/u01-pattern-arp.md` on the U01 branch).
* **Classic reference**: K5 is not merged wholesale; its files live on the
  Classic lineage and use the older `forge_score`/`forge_print` layout. A
  future port must rebase the ideas onto current `BoundSource::live_midi` /
  `RecipeScore` / `Plan` structure rather than cherry-picking the branch.

## 5. Test added (not run)

`experimental/rune/tests/nl1_compat.rs`:
`k5_midi_fx_track_record_is_preserved_but_not_applied_by_rune`

It creates a live Forge track with one C4 note and derives that track's wire
index from the `TrackId` returned by `add_forge_track` (the project also
contains the default seeded audio track), injects the K5 chord record into the
selected track in the saved wire, reopens it by that `TrackId` and asserts:

1. `Controller::open` accepts the project and preserves the exact
   `org.rizzdaw.midi-fx` value in track passthrough;
2. `forge_midi_sources` / `midi_grid` still show exactly the written C4 note
   (no chord expansion), i.e. current Rune ignores the chain;
3. a Rune `save_copy` round-trips the opaque record unchanged;
4. a future version-2 record is also accepted as opaque metadata (no K5
   admission guard yet).

Replay command (run by the lead with the build slot):

```powershell
cargo test --locked --offline --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --test nl1_compat k5_midi_fx_track_record_is_preserved_but_not_applied_by_rune -- --exact --test-threads=1
```

This test was not compiled or executed by this subagent. `rustfmt --check` was
run on the edited test file; see the commit/handoff note.

## 6. Not verified / limitations

* No cargo build, test, clippy or application run was performed in this
  worktree (lead owns the build slot). The new test is unrun and uncompiled;
  type checking is by source inspection against existing helpers in
  `nl1_compat.rs`.
* K5 runtime claims are taken from its committed source/tests and the
  historical ledger (`docs/next-level/ledger.md` K5 section: private NL2
  verification passed engine/persist/CLI/Classic freeze tests; live
  expression/playback contract remained open there). They are not
  independently re-run here and do not qualify current Rune.
* No listening claim; all findings are static source/git evidence plus the
  unrun characterization test.
