# AWK01 — Plugin Parameter Knob Inspector

## Seam

`experimental/rune/src/studio/awk_controls` is split into a drawing-free interaction module (`interaction.rs`) and a Rune view (`inspector.rs`). Neither module depends on `rizz_core`, `rizz_plugin`, or `DocumentController`.

- **Read-only input (`EffectSnapshot`, `ParamSnapshot`):** The host supplies the selected effect's `(target, instance, generation)`, track/effect names, lifecycle status (`Live`, `Bypassed`, `Restarting`, `Offline(reason)`), optional native window state (`editor: Option<bool>`), `last_touched`, and a shared slice `Arc<[ParamSnapshot]>`. Hosts should increment `generation` whenever selection, lifecycle status, or the parameter list changes structurally.
- **Typed output (`Intent`):** Input handlers queue `Begin`, `Set`, `Commit`, `Cancel`, and `OpenEditor` into `InspectorState` and notify the host to drain them. `inspector::view` accepts `&S` (immutable) and never mutates `InspectorState` or emits intents while rendering (using only a pure read-only display-plan memo cache keyed by `Arc::ptr_eq` on `params`).
- **Addressing (`Address`):** Every parameter intent carries `{ target, instance, param, generation }`, pinning the gesture to the exact selection generation that started it.

## Interaction Rules and Rationale

1. **Address-bound gestures:** Every `Set`, `Commit`, and `Cancel` uses the `Address` captured at `Begin`, preventing cross-instance writes if selection shifts mid-drag.
2. **Single `Cancel`, zero stale writes on invalidation:** If `generation`, `target`, or `instance` changes, the parameter disappears or turns read-only, or the effect stops being `Live` during an active gesture, `reconcile` emits exactly one `Cancel { at, restore }` for the old address and suppresses all subsequent moves and the eventual release of that press. This protects the audio/plugin host from late pointer-up commits against a different or removed insert. A cancelled keyboard gesture works the same way: auto-repeats of the still-held key are ignored until it is released or its control loses focus.
3. **Escape rollback:** Pressing Escape during a pointer drag or held keyboard step cancels the gesture and emits `Cancel { at, restore }` with the gesture's starting value rather than committing. Escape cancellation is mounted on `awk-inspector` (both `on_key_preview` and conditional `on_escape` while a gesture is active) as well as individual controls, so rollback still works if focus moves or a virtualized row scrolls out mid-gesture.
4. **Outside-change coexistence:** External writes (automation or a plugin's own native window) update the snapshot and display without emitting intents. While the user holds an active gesture on that same parameter, the user's in-flight value remains on screen so automation playback cannot fight the drag.
5. **Single gesture, finite deduplicated writes:** Only one gesture may run at a time—context menus and the "Type in value" dialog cannot open or emit one-shot mutations (`Paste`, `Reset`, `Type`) during an active gesture, nor can new gestures start while the type-in dialog is open. Every `Set` is sanitized (`0.0..=1.0`, finite, `-0.0` normalized to `+0.0`, quantized to whole steps when stepped) and suppressed unless the value actually changed.

## Key Design Trade-Offs

- **Incremental vertical drag with live modifiers:** Drag deltas are integrated step-by-step from `dy - last_dy` using live `Tx::mods()`. Toggling `Ctrl` (10× fine sensitivity) mid-drag never jumps because past travel is already accumulated. Crossing the parameter's default catches in a 12 pt rest detent that `Shift` bypasses.
- **Virtualized rows plus structural invalidation and logical keyboard order:** Lists up to 1,500+ parameters render through Rune's `El::virtual_rows` with `VirtualFill::Lazy` and exact per-row heights so only visible rows plus small overscan mount. `virtual_rows_version` and `virtual_row_heights_version` include a deterministic hash of the planned row layout (`structure_hash`) alongside `(target, instance, generation, cols)`, so even in-place parameter additions, removals, or reorders without a host `generation` bump never leave row keys or heights stale. Duplicate parameter IDs are deduplicated first-wins so element keys and `Tab`/`Shift+Tab`/`Home`/`End` navigation stay strictly unique and loop-free.
- **Disambiguation and honest formatting:** Host `value_text` is shown verbatim; when absent, the panel shows an explicitly marked normalized percentage (`40.0% (norm)`) with `-0.0` normalized to `+0.0` and never invents units. Empty and whitespace-only module names normalize to `"General"` for both grouping and disambiguation so `""` and `"General"` cannot collide; duplicate parameter names append the normalized module, or `#<id>` when the normalized module also collides (such as KickNull's two `Mode` parameters in `Duck`).
- **Local UI state:** Pins (`HashMap<u128, Vec<u32>>` keyed by plugin instance) and the Copy/Paste slot live in `InspectorState` so switching effects preserves per-instance pins without polluting host undo history. The overlay validates `type_entry` against the current snapshot before rendering so a snapshot change without eager `reconcile` never displays a stale dialog.

## Alternative Considered

We considered embedding `DocumentController` calls directly inside the Rune view, mirroring the existing `experimental/rune/src/studio/plugins.rs` panel (which queries `ctl.effect_params(instance)` on every render and calls `ctl.set_effect_param(...)` directly from button handlers). We rejected that design because it couples layout/rendering to live plugin queries, makes headless verification without real CLAP/VST3 binaries impossible, and leaves stale-pointer/generation races unguarded across every control handler. The snapshot-and-intent seam isolates those invariants in one testable state machine while keeping Studio integration a thin adapter.

## What Is Not Proven Here

This slice is verified against `mock_host.rs` in `experimental/awk-controls-preview`, **not** against live CLAP or VST3 plugins. Real audio-thread parameter smoothing, plugin-initiated parameter-change feedback, native OS editor window embedding/focus stealing, restart latency, and save/reopen persistence remain unproven until Studio wires this module to `DocumentController`.

## Host Gaps Required Before Full Studio Integration

1. **Text-to-value parsing:** `PluginHostService` currently formats parameter values to display strings (`value_text`) but cannot parse unit-bearing text (such as `"-6 dB"` or `"440 Hz"`) back into normalized values. Until the host exposes plugin text-to-value conversion, "Type in value" accepts percentages (`50%`) and unit-interval numbers (`0.5`) and refuses unit suffixes with an inline error.
2. **Undo-clean gesture cancellation:** `DocumentController::set_effect_param` marks the plugin instance dirty and `poll_plugins` commits a history snapshot after 500 ms of quiet. Emitting `Cancel { at, restore }` restores the parameter value, but without host-side gesture transaction tracking (suppressing dirty/commit when the restored state matches the pre-gesture snapshot), a cancelled drag can still leave a redundant undo entry.
