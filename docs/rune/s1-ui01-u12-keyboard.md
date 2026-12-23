# UI01-U12 keyboard and navigation recovery — static audit and measurement tests

Worktree `C:\Users\kyle\projects\rizzdawui\.worktrees\u12-keyboard`, branch
`task/s1-ui01-u12-keyboard`, base `afa702af8e863b22210d216f6fc5c598d9f2a18a`.
Scope is ordinary Studio with pinned features `workspace-experimental,manifold-experimental`.
This subagent could read sources and run lightweight `git` / `rustfmt` parsing only;
**no compiler, test binary, Clippy or runtime was run**. Numbers marked source-derived
come from the element/focusability rules in the code; numbers marked measured are printed
by the new tests for the lead's build slot. The historical "77 Tab presses to a Forge
control" figure was not located in source and is not claimed here.

## Before / after source-level traversal

| Surface | Before | After | Source-derived stops |
|---|---|---|---|
| Compose editor tab strip | Every mounted tab face calls `t.interactive(face)` = `.focusable(true)` (pre-change `tab_face` in `workspace_ui/strip.rs`). The overflow trigger is also `interactive`. | Only the roving face is focusable: `.interactive(face).focusable(focused)` (`focused = state.focus == index`). Other faces stay mounted, named, hit-testable and roving-reachable. Pointer press dispatches `ClickTab` and calls `focus_when_shown` on the clicked face. | Let `N = Panel::EDITORS.len()` (12 with `manifold-experimental`, 10 without), `V = win_end - win_start <= MAX_VISIBLE_TABS = 8`, `H = N - V`. Before: inline strip has `V + (H>0 ? 1 : 0)` focus stops. At 1920x1080: `N=12`, `V=8`, `H=4` (the face-width sum for 8 titles is 653 <= budget `1188-48-2*S2`, capped at 8) -> **9 inline stops** before, **2** after (1 roving face + 1 overflow trigger), a 7-stop reduction per header pass with manifold (without manifold `N=10`, `H=2`, same 9 -> 2). At 720x840: `V=1`, `H=11` because Notes+Automation face widths 97+97 exceed budget `224-48-2*S2`; the strip already mounts only one face, so inline count is **2** (one face + trigger) before and after — compact gain is preserved single-stop/roving reveal, not a count drop. Open overflow popup still adds the `H` modal rows (`wui-of-*`) in both versions. |
| Compose overflow popup | `wui-overflow-list` (`role=menu`, `a11y_modal`, `modal_tx`) mounts one `.focusable(true)` `wui-of-*` row per hidden tab; on_mount focuses the first hidden row; `on_key_preview` owns Escape, Enter/Space, Up/Down/Tab. `select` closes the popup and calls `focus_when_shown(wui-tab-key, true)`. | Unchanged. Inline faces and overflow rows still partition all tabs exactly once. | Same `H` modal rows; background strip remains mounted but modal focus/masking precedence is untouched. |
| Forge dock | `forge/dock.rs`: `forge-editor` root `.focusable(true)`; all bound children `.focusable(false)`; `dock.finish` sets `role=toolbar`, active descendant and key preview. Direct pedal entry temporarily makes the root non-focusable and the selected radio face focusable, still one stop. Preview ignores keys while the picker is open or `tx.text_focused()`. | Unchanged. | Exactly **1** `forge-*` stop (`forge-editor`) on normal dock and direct entry; existing window budget <= 24 (`forge/editor.rs` FocusBudget) and new test prints the actual window stop count. |
| Bottom tabs and panel actions | `bottom.rs`: `bottom-tabs` is one focusable `toolbar`; the three tab faces are `.focusable(false)` with `focus_ring_for("bottom-tabs")`. On Mixer/Devices, `bottom-actions` is one focusable `toolbar`; Zoom/Float are `.focusable(false)`. Editor intentionally keeps Compose/Zoom/Float/Close as separate actions because the Compose button sits between them (`bottom.rs:168-193`). | Unchanged. | `bottom-tabs` + `bottom-actions` + `bottom-close` = 3 bottom-slot stops on Mixer/Devices (plus `resize-bottom` splitter elsewhere). On Editor: `bottom-tabs`, `workspace-compose` (when active layout fits), Zoom, Float, Close = 5 (feature-dependent Compose button). |
| Notes editor | `notes.rs`: `notes-toolbar` is one composite stop (toolbar items non-focusable); `notes-grid` is the second stop; ruler ticks are passive text. | Unchanged. Existing `notes.rs:5292` asserts exactly 2 focusables in the standalone editor. | **2** stops total (`notes-toolbar`, `notes-grid`). |
| Footer path actions | `project-path-actions` is one composite stop; `project-open-path` and `project-save-path` are non-focusable named members; Tab/Shift+Tab/arrows/Enter/Escape covered by `session/path_tests.rs:33`. | Unchanged. | **1** footer path stop. |
| Toolbar grouping / other composites | Menus (menu bar triggers are individual buttons; open menu is one focusable popup with roving item cursor), workspace-creation chooser, placement chooser, overflow trigger and bottom composites already use explicit ownership. | No shared workspace reducer/state/key/menu/precedence changes. Only `strip.rs` focusability, pointer focus handoff and `aria_disabled` changed in shared chrome. | No new stops; overflow trigger remains the only new sibling stop inside `compose-tabs`. |

### Source evidence for the claims

- `experimental/rune/src/studio/workspace_ui/strip.rs`
  - `tab_face` sets `aria_disabled(disabled)`, `.interactive(face).focusable(focused).focus_selected(focused)`; `on_press` dispatches `ClickTab` then `focus_when_shown(wui-tab-{key}, false)`; `on_key_preview` still handles only unmodified Left/Right/Home/End/Enter and moves framework focus to the new roving tab.
  - `faces` mounts only the measured window `win_start..win_end`; `visible_window_width` remains unchanged.
- `experimental/rune/src/studio/workspace/tabs.rs`: `compose-tabs` keeps the same tree order (`faces` then `wui-overflow` trigger then modal popup); `select`/`dismiss` focus restoration unchanged.
- `experimental/rune/src/studio/workspace.rs`: outer `compose-tabs` `on_key_preview` still keys placement off `tx.focused()` = `wui-tab-*`; roving focus retains the per-tab focus key, so Alt+Enter/Alt+arrow placement and the `wui-tab-grains` Tab handoff are unchanged.

### Modal, Escape, Return/Space and text/IME boundaries

- `workspace::escape` order is untouched: overflow dismiss (focus `wui-overflow`), add chooser, docking chooser, drag cancel, open menu, divider preview, solo restore. Existing tests cover menu/placement/palette modal paths; the new test verifies overflow Escape restores the trigger and changes no active editor.
- Global `studio_key` / `studio_key_capture` are untouched. `local_keyboard` still blocks global shortcuts while text/entry/IME owns keyboard (`text_focused`, `project_path.owns_keyboard`, tempo entry, prompt, Forge replace, commands, dock modal, extended modifier).
- A focused tab still does **not** handle Space; pure Space remains global play/stop (verified by the new test in the real runtime), while Enter activates the roving tab. Modifier chords on a tab still fall through (`cmd/ctrl/alt/logo` guard).
- The Forge dock still yields navigation while `tx.text_focused()` or its picker is active (existing source and tests). Notes/footer/Forge existing regressions remain the coverage for text entry and IME.
- Disabled tabs are discoverable: `Action::MoveFocus`/`FocusFirst`/`FocusLast` can land on a disabled tab, it becomes the roving focusable face and reads its help reason, but `activate()` emits nothing. `tab_face` now publishes `aria_disabled(true)` for that state (previously only overflow rows did). The preview test that imports the shared module was updated to assert the off-stop disabled face is not a separate stop and becomes focusable when roving reaches it.

## Executable tests added (not run here)

All are in `experimental/rune/src/studio/keyboard_ownership.rs` (mounted by
`experimental/rune/src/bin/studio.rs` under `#[cfg(test)]`). They use
`studio_input(...).headless_runtime(...)`, the real `Studio` view, real Rune key/Tab
events, real `elements()`/accessibility JSON, and isolated `Staging` projects.
They print `U12 ...` lines under `--nocapture` with measured counts and full cycles.

1. `forge_dock_is_one_roving_stop_and_tab_leaves_to_neighbour`
   - sets up a real Forge track/docked editor in Arrange bottom Devices at 1280x720;
   - asserts the only focusable `forge-*` element is `forge-editor`;
   - asserts window focusable count <= 24; Right/Left rove active descendant without leaving root; Tab leaves to a non-`forge-*` neighbour and Shift+Tab returns preserving active control;
   - runs a full window Shift+Tab cycle from `arrangement` (forward Tab at Arrangement is the existing bottom-slot toggle command) and checks no lost/repeated stops and reachability of `arrangement`, `bottom-tabs`, `forge-editor`; asserts document/undo unchanged.
2. `bottom_tabs_and_actions_are_composite_stops_with_tab_handoff`
   - Mixer bottom tab at 1280x720: asserts `bottom-tabs` and `bottom-actions` are focusable toolbars with zero focusable children, all three tab faces non-focusable, Zoom/Float non-focusable;
   - drives real Right/Left/Enter roving and Tab/Shift+Tab handoff (`bottom-tabs` -> `bottom-actions` -> `bottom-close` and back);
   - switches to Editor via keyboard, runs a full window Shift+Tab cycle, checks `arrangement`, `bottom-tabs`, `bottom-close`, `resize-bottom` are reachable and no `bottom-tab-*` face appears as a stop.
3. `compose_strip_is_one_roving_stop_and_every_tab_stays_reachable` (`workspace-experimental`)
   - mounts Workspace at 1920x1080 with a MIDI clip; asserts tablist name/role, all tab face labels non-empty, overflow trigger named with exact hidden count;
   - asserts inline strip focusables == one (the roving face) and logs `tabs`, `visible`, `hidden`;
   - presses Right `count` times: every tab (including overflowed ones) gets roving focus, mounts inline and is the only focusable strip face, while `active` never changes; End/Home reveal last/first; Enter activates Automation and keeps focus;
   - from the focused first tab, Tab leaves for `wui-overflow` (not the next face), Shift+Tab returns to the same tab;
   - pointer-clicks a mounted non-focused tab and asserts active/focus/roving index update and Right continues from it;
   - opens overflow: asserts it focuses the first hidden row, lists exactly the hidden tabs in presentation order (no duplicates of visible tabs), inline+overflow cover every tab exactly once; Escape closes and focuses `wui-overflow`; reopen, End+Enter selects/focuses the last hidden tab revealed inline;
   - synthetically disables tab 0: Home still reaches it as a focusable roving stop and Enter never activates nor edits;
   - pure Space from the focused tab still reaches global transport (`pending > 0`) without activating the tab or editing the document.
4. `compose_strip_compact_layout_keeps_one_stop_and_reveals_roving_focus` (`workspace-experimental`)
   - repeats stop-count and roving reachability at 720x840, asserting every focused tab stays mounted inside the 720x840 viewport while overflow changes. Because the compact window already mounts one face, this is a regression/measurement guard rather than a pre-change failure.

Expected pre-change failure on the base source: `compose_strip_is_one_roving_stop_and_every_tab_stays_reachable` fails at the single-strip-focusable assertion (8 faces focusable at 1920x1080 with manifold) and at the Tab-from-first-tab assertion (lands on the next face). Tests 1, 2 and 4 are regression/measurement guards for already-working or single-face cases.

## Suggested lead commands (not run by this subagent)

```powershell
cargo test --locked --manifest-path experimental/rune/Cargo.toml `
  --features workspace-experimental,manifold-experimental --bin studio `
  keyboard_ownership:: -- --nocapture --test-threads=1
```

Run once with `--nocapture` to record the measured `U12 ...` focus-stop counts and
`Shift+Tab cycle (...)` sequences. Then run the surrounding existing regressions for
`workspace::placement_tests`, `workspace::tabs`, `notes::group_journey`, `forge::editor`,
`bottom::tests`, `notes::tests::toolbar` / `the_whole_editor_costs_exactly_two_keyboard_stops`,
`session::path_tests`, and the existing `keyboard_ownership` tests. The preview crate
(`experimental/workspace-ui-preview`) imports `workspace_ui/strip.rs` directly; its
`uiw18_disabled_tab_focusable_but_never_activates` test was updated to the roving contract
but was not compiled here.

## Ownership, shared boundaries and open items

- Shared owner note: `workspace_ui/strip.rs` is Astra-owned workspace chrome. The change
  keeps `Host`, `State`, `Action`, `Intent`, `visible_window_width`, keys and host
  consequence paths unchanged, so U02's picker/chrome surface work should not overlap this
  file unless it also edits the shared strip. `welcome.rs` was not touched (U11).
- `experimental/workspace-ui-preview/src/harness_tests.rs` was adjusted only for the
  shared-module contract change; no preview build/test was run.
- Existing `strip.rs` has pre-existing formatting differences under local `rustfmt` in
  untouched lines; the edited hunk itself is formatted clean in the new test file and
  style-matched in `strip.rs`. No `cargo fmt` rewrite was run.
- Not verified here: compilation, actual runtime counts/cycles, Windows UIA/AT-SPI
  announcements, IME composition in a native window, physical audio and the full Windows
  gate. The 77-press historical path remains unreproduced.
