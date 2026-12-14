# U · Usability: from first launch to finished track

Read [README](README.md), [context.md](context.md) §2 (UI), [signal.md](../signal.md),
[workspace.md](../workspace.md), and `crates/rizz-ui/src/model/` and
`views/`. The Windows agent is testing the Rune frontend, so every U card
keeps logic in **framework-free view-models** that both frontends can use.

## U0 — UX audit and view-model boundary (Astra)

1. **Heuristic audit** of the shipping egui app (`cargo run --locked -p
   rizzdaw -- --null-audio "examples/night-market/Night Market.rizz.json"`).
   Look at discoverability, consistency, feedback, error recovery,
   keyboard access and novice paths. Record the top 25 issues with
   severity in `docs/evidence/T-<n>-ux-audit.md`. Card owners use it, and
   U1–U8 may absorb items.
2. **The boundary:** create `crates/rizz-ui/src/vm/` (or justify another
   location) for view-models. They're plain Rust structs and enums that
   produce draw data and consume user intents, which become `EditCommand`s
   via `DocumentController`. **No egui imports.**
   - Provide one fully worked example: move the existing device card for
     Filter to view-model plus thin view, with tests.
   - Document the pattern in `docs/next-level/viewmodel-pattern.md`. Every
     Flash UI card follows it.
3. **Style guide** for new controls: the knob and slider look, the
   modulation ring, the help-card format, and spacing. Keep the Signal
   visual language: Inter, JetBrains Mono readouts, compact sections, cyan
   navigation and preview, lavender output.

## U1 — First run and "New from style" (Flash)

Depends on U0 and G6.

- **A welcome view** with three choices:
  - **Start from a style** (a gallery of G packs with a 10-second preview
    each, rendered on demand and cached);
  - **Open a demo** (showcase and factory);
  - **Empty project**.
- **A non-blocking guided tour:** 6 steps (play, mute a track, open the
  Forge macro, change the wobble rate, add Pump, export). Skippable,
  never shown again once done, and re-openable from Help.
- Tests: view-model state machine; the tour persists completion in
  preferences; nothing blocks CLI or automation launches (respect
  `--no-start-dialog` and the existing Q-lane flags).

## U2 — Unified browser (Flash)

Depends on U0.

- **One browser** for Forge presets, Inspire presets, effect devices,
  factory chains, rack presets, drum kits, styles, samples and MIDI.
- **Tag filters:** type, genre, character and key.
- **Search, favourites and recents.** Reuse the existing ones from
  [inspire-browser.md](../inspire-browser.md).
- **Audition:** play the preset or sample in key at the project tempo.
- **Drag and drop:** to a track or device slot. **Enter** applies to the
  selected track.
- Tests: view-model filtering and sorting; drag targets produce the right
  `EditCommand`s.

## U3 — Contextual help from the registry (Flash)

Depends on U0.

- **Hovering any control** for 600 ms shows a help card from the parameter
  registry: name, value with unit, range, a one-sentence "what it does", and
  a "try" tip.
- **F1** opens the matching doc anchor.
- **Registry entries without help text fail a test.** The orchestrator
  assigns Flash builders to write the missing text.
- Tests: coverage, so every registry key has help; the card view-model.

## U4 — Undo history panel (Flash)

Depends on U0.

- A list of named history entries, from `EditCommand` labels. Click to jump
  back or forward, with the current position marked.
- Add labels to any `EditCommand` that lacks a human-readable one.
- Tests: jumping N steps equals N undos; labels exist for every command
  variant.

## U5 — Knob ergonomics and modulation rings (Flash)

Depends on U0. The rings need M2.

- **On every continuous control:**
  - double-click resets to the default;
  - Shift-drag is fine adjustment (×0.1);
  - the mouse wheel steps;
  - Ctrl-click (or Enter when focused) types a value with units, so
    "1.2k", "-6dB" and "1/8T" parse.
- **The modulation ring** shows base and range, from M2 when present.
- Tests: the value parser (units and musical divisions); the reset; fine
  drag.

## U6 — Plain-language errors and status (Flash)

- **Audit user-visible error strings**, in the app and CLI messages shown in
  the UI. Rewrite them as *what happened, why, what to do*.
- Keep machine error codes unchanged for agents.
- Add a test listing the user-facing strings, so new ones get reviewed.

## U7 — Keyboard and accessibility for new panels (Flash)

Depends on U0.

- Tab order, screen-reader labels and shortcut entries for Forge, the
  modulators, the browser, the launcher (when present) and the style
  gallery.
- Extend the keymap conflict test to cover the new shortcuts.

## U8 — CPU meter breakdown (Flash)

Depends on U0. Clicking the CPU meter shows per-track engine cost and the
top devices, **from real engine telemetry only**. If a measurement doesn't
exist, add it in the engine first (an Astra-reviewed lease) or leave it out.
Include a "freeze this track" shortcut for the most expensive track.

## U9 — Rune adapters (Astra; conditional)

Only after the owner decides to continue Rune (its R5 decision). Map the U0
view-models (Forge, modulation, browser, style gallery) into Rune
components in `experimental/rune`, with that workspace's own tests. Skip
this card if Rune is paused.
