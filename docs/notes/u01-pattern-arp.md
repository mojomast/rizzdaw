# U01 — Graphical arpeggiator pitch editing (Pattern editor)

Authorized base: `afa702af8e863b22210d216f6fc5c598d9f2a18a`
Topic branch: `task/s1-ui01-u01-arp`
Issue reference: #107

## Delivered

The existing `workspace_ui/arp_lane.rs` graphical lane is now bound to the real
Studio Pattern editor instead of being an unused component:

- **Production host:** `Studio` implements `ArpLaneHost` in
  `experimental/rune/src/studio/pattern_panel.rs`. `ArpLaneModel` is rebuilt
  from the current `PatternModel` on every revision change; it never owns
  independent musical state.
- **Real edits:** pointer drag / keyboard intents become
  `PatternAction::SetArp` through the existing reducer and `SetArpStep` host
  path. `Take::preview_append` and `Take::commit` remain the only ways to
  hear, append and persist notes; the controller was not changed.
- **Pattern mapping:** a hit step maps to its pitch offset (`arp[i]` or base
  key `0`); a rest maps to `ArpStep.offset = None`. Offset `0` is stored as
  `None` (base key). Offsets are clamped to `±24` and to the valid MIDI key
  range for the current base key; `patterns::reduce` enforces the same range.
- **Editing:** pointer vertical drag (one commit on release, no mid-gesture
  host writes; a cancelled drag on Escape/focus loss/modal takeover discards
  the in-flight value), `Left/Right` cursor, `Up/Down` ±1 semitone,
  `Shift+Up/Down` ±12, `Home/Delete/Backspace` reset, and a `Reset pitch`
  button. Readout shows step, signed offset, resulting MIDI key and global
  gate (compact form in narrow panes). The six existing keyboard spinbuttons
  (`wui-pattern-rhythm-ctl-*`, role spinbutton, arrow keys) remain mounted
  beside the pointer `+/-` steppers.
- **Transforms:** `Earlier/Later/Reverse` keep each pitch attached to its
  hit; `Clear/Reset` clear offsets; changing the Euclidean `Rotation`
  parameter rotates the pitch lane by the same cyclic delta as the hit mask;
  step-count changes truncate offsets beyond the visible steps and never
  resurface dropped offsets.
- **Layout:** the Pattern panel composes the existing ring, exact `+/-` and
  keyboard spinbuttons, Preview/Commit actions, hit transforms, the graphical
  arp lane and the MIDI event preview in a 640x300-compatible grid. Its local
  minimum width in `studio/workspace.rs` changed from 760 to 640 (a small
  shared-workspace change flagged for Astra); at 1280x720 with the default
  Compose split the 640-wide Pattern pane shows the full lane, Reset button
  and all eight default steps without horizontal scrolling. Panes narrower
  than 640 still use the workspace horizontal scroll; taller panes grow the
  event list.
- **Preview/commit:** preview rows and committed MIDI notes show the edited
  keys; appends place the next bar after existing material; undo/redo and
  cold reopen retain the committed notes.

## Capability truth / deliberate limits

Pattern has one global `Gate %` for all steps. The lane is built with
`gates_supported: false`, draws full-step pitch bars (no gate-width
implication), refuses horizontal gate drags and `NudgeGate`/`Ctrl+Up/Down`,
and displays the read-only global gate percentage. No per-step gate control
was invented.

### Required extension for per-step gates (separate work)

Per-step gate editing needs an explicit production model extension:

1. `PatternModel` and `Rhythm` gain a per-step gate lane (e.g.
   `Vec<Option<f32>>` or fractions mapped to note durations), validated
   alongside `gate_percent` and persisted only through the existing MIDI
   note `duration` field on commit (no new project schema is required for
   committed notes, but the Pattern draft model must supply it).
2. `ArpLaneHost`/`ArpLaneIntent::GateSet` maps to `PatternIntent::SetGateStep`
   and the host transaction, with stale-revision checks and preview
   invalidation; global `Gate %` remains a multiplier/default for steps
   without an override.
3. Update `arp_lane` `gates_supported: true`, mount horizontal drag and
   `Ctrl+Up/Down`, and add tests for clamp `[0,1]`, per-step duration,
   transforms/rotation, undo/redo and cold reopen.

## Evidence (this branch)

- Build (offline, locked, private target dir):
  `cargo +1.100.1 test --locked --offline --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio --lib --no-run --message-format=json` — exit 0 (4m05s cold, later incremental).
- Exact test discovery: `pattern_panel::tests::*` = 15 tests; 15/15 pass,
  including nine new U01 cases:
  - `pattern_panel::tests::ui01_pointer_drag_edits_pitch_once_and_rest_keeps_honest_readout`
  - `pattern_panel::tests::ui01_keyboard_pitch_reset_and_negative_offsets_are_exact`
  - `pattern_panel::tests::ui01_pitch_preview_append_undo_redo_and_cold_reopen`
  - `pattern_panel::tests::ui01_rotation_transforms_and_step_count_keep_pitches_attached`
  - `pattern_panel::tests::ui01_stale_and_out_of_range_actions_are_refused_and_global_gate_stays_global`
  - `pattern_panel::tests::ui01_cancelled_drag_discards_in_flight_pitch`
  - `pattern_panel::tests::ui01_reset_works_after_repeated_and_failed_preview`
  - `pattern_panel::tests::ui01_pattern_controls_keep_keyboard_spinbuttons`
  - `pattern_panel::tests::ui01_compose_pattern_at_1280x720_shows_full_lane`
- Existing `forge::editor::pattern_tests::*` = 9/9 pass against the updated
  Pattern surface.
- Numerical MIDI proof in the append/reopen case: default keys `[48,48,48]`
  become `[55,48,48]` for the first take and `[55,53,48]` for the appended
  take; notes are identical from `Controller::open` after `save_as`.
- Undo/redo: one undo entry per commit; undo restores the original document
  pointer and empty starter; redo restores exact notes; draft edits create
  no history entry.
- Independent review corrections: cancelled pointer drags no longer commit;
  Preview always refreshes the arp projection so Reset works after repeated
  or failed previews; Studio keeps the UIW10 keyboard spinbuttons; 1280x720
  Compose visibility is covered.
