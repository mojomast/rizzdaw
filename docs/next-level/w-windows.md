# W · Windows and screens: a mixer you can pull onto a second monitor

Read [README](README.md), [context.md](context.md) §2 "UI", and the code
first:
- `crates/rizz-ui/src/app_shell/docks.rs`: `mixer_panel`, `DockState`,
  `full_mixer`, and `DockTab::Mixer`;
- `crates/rizz-ui/src/views/mixer/`;
- `apps/rizzdaw/src/app.rs` (`update`, close handling, and the
  `ViewportCommand` uses);
- `apps/rizzdaw/src/main.rs` (`NativeOptions.viewport`).

## Why

Today the mixer is a dock tab (with a "Full mixer" toggle) inside the one
main window. Producers with two screens want the arrangement on one and
the mixer on the other.

The stack already supports this:
- the app is eframe/egui **0.38** on wgpu 30;
- egui's viewport API opens real native windows on native eframe (not on
  the web), with `Context::show_viewport_immediate` and
  `show_viewport_deferred`;
- `ViewportClass::Embedded` is the fallback when the integration has no
  multi-window support, and draws the viewport as a window inside the
  parent.

Nothing in the app uses child viewports yet.

## Invariants for every W card

- **The audio and engine are untouched.** This is UI only. A detached
  mixer reads the same model and emits the same `ModelAction`s through
  the same undo stack.
- **One source of truth.** No second copy of the document or mixer state.
  The detached window draws from the same `UiModel` and `DockState`.
- **Preferences, not projects.** Window geometry lives in user
  preferences. Opening a project on another machine never moves windows.
- **Tests run headless.** kittest harnesses force embedded viewports, so
  every W test runs in CI without a display.
- **View-models:** layout logic for the big mixer goes into
  `crates/rizz-ui/src/vm/mixer.rs` (shared with B6), so Rune can reuse it.

## W0 — Detachable panels design and spike (Astra)

Deliverables: `docs/next-level/detached-windows.md`, and a working spike
behind a dev flag in `crates/rizz-ui/src/app_shell/detached.rs`.

Decide and prove the following, measured in a **release build**:

1. **Immediate vs deferred viewport.**
   - Immediate is simplest: the closure gets the same `&mut` state the
     dock uses, so `mixer_panel(ui, state, model, intents)` can be called
     as-is. But it repaints together with its parent, so up to N× the UI
     work.
   - Deferred repaints independently, but needs shared state behind a
     `Send + Sync` handle.
   - Measure the UI frame time in both windows while playing a 32-track
     project with meters animating.
   - **Recommend immediate unless total UI CPU rises by more than 35%.**
     Record the numbers in the design doc.
2. **GPU paint callbacks.** The waveform and visualizer use custom wgpu
   callbacks (`widgets/waveform`, `views/visualizer/gpu.rs`). Prove they
   render correctly in a child viewport, or document why the mixer never
   needs them.
3. **Input routing.**
   - Transport and global shortcuts (Space, undo/redo, save) must work
     while the mixer window has focus. Route them through the same
     keymap; U7 later replaces it.
   - Text fields in the mixer must not trigger shortcuts.
4. **Lifecycle:**
   - closing the mixer window re-docks it;
   - closing the main window closes both, and runs the existing
     unsaved-changes prompt (`app.rs` `close_requested`);
   - a quit from either window behaves the same.
5. **Geometry:**
   - persist the outer position, inner size, maximised/fullscreen state
     and a monitor hint;
   - if the saved monitor no longer exists, centre on the main window's
     monitor;
   - never restore off-screen.
6. **Fallback.** When `embed_viewports` is on (tests, unsupported
   platforms), the detached mixer is an egui window inside the main
   window, so the feature degrades instead of disappearing.
7. **Generalisation:** a `DetachablePanel` id (`Mixer`, later `Devices`
   and `Browser`) so W3 adds panels without new plumbing.

Write red kittest tests for W1, in embedded mode, in
`apps/rizzdaw/tests/mixer_window.rs`:
- detach;
- re-dock on close;
- a placeholder appears in the dock;
- Space toggles the transport with the mixer focused.

## W1 — Detach and re-dock the mixer (Flash, Windows verification)

Depends on W0. Implement W0's design:
- **Controls:** a "Pop out" button on the mixer dock header, the
  View → "Mixer in separate window" menu item, and the shortcut
  **Ctrl+Shift+M** (⌘⇧M on macOS). Check the keymap for conflicts first.
- **The dock tab** shows a placeholder ("Mixer is open in its own window
  · Bring back") while the window is detached.
- **Window title:** "Mixer — <project name>". Use the app icon.
- **Persistence:** save geometry on move, resize and close (debounced),
  and restore it on the next detach and the next launch.
- **Preference:** "Open mixer detached on launch", off by default.
- **Tests:**
  - W0's red tests;
  - preference round trip;
  - geometry clamping (an off-screen saved rect is pulled back on-screen);
  - no change to the existing `mixer_return_round_trip_uses_the_native_undo_stack`
    test.
- **Windows checks (handoff):**
  - drag the window to a second monitor at 150% while the main window is
    at 100%: text is crisp and meters are smooth;
  - maximise and restore;
  - unplug the second monitor and relaunch;
  - Alt+Tab focus;
  - Space plays from the mixer window.

## W2 — The big-screen mixer layout (Flash, Windows verification)

Depends on W1 and B6. When the mixer has a window of its own, use the
room. All logic goes in `vm/mixer.rs`, with views in
`views/mixer/layout.rs`.
- **Strip widths:** S, M or L (a toggle that's remembered). L shows all 8
  sends, the duck panel and the insert list for each strip.
- **Groups:** fold the strips of each group under it, with collapse and
  expand.
- **Returns:** pinned in a section on the right, with the master always
  visible at the far right.
- **Meters:** peak plus RMS, with a clip indicator that holds until
  clicked. Gain-reduction readouts come from X10 when it exists; leave a
  slot for them.
- **Scrolling:** horizontal with a minimap when strips overflow. Strip
  names are editable inline.
- **Scale:** at 1280×720 inside the docked panel, the layout falls back
  to today's compact strips.
- **Tests:** view-model layout tests (widths, folding, overflow) and a
  kittest snapshot at 1920×1080.

## W3 — More panels and two-screen layouts (Flash)

Depends on W1. NL2.
- Make **Devices** and **Browser** detachable through `DetachablePanel`.
- **Saved workspace layouts:** "Single screen", "Two screens: arrange
  here, mixer and devices there", plus user-saved layouts. These are
  stored in preferences and switched from the View menu.
- **Tests:** a layout round trip and an embedded-mode detach test per
  panel.
