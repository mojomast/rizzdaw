# Studio after WSP2 · six connections to existing work

**Planning only at `16371d089`.** [Backlog](wsp2-post-wsp2.md) → proposed review units, not assignments or changes to [qualification](wsp2-queues.md). Kyle decides thaw, product scope and distribution separately; Astra owns Studio integration, Baba independent musician acceptance. WS-MODEL, Shared UIW397+, Forge FW301+, AWK01/#16 and AWK02+ stay reserved. No PR import or preview-host adoption. M = one host workflow; L = cross-subsystem or native qualification. Paths under `studio/` and `controller/` are relative to `experimental/rune/src/`.

**Order after approval:** start with the read-only key meter and the keyboard scope contract. Require the latter for every new interaction. Review each numbered phase independently; prove controller behavior before mounting controls. Content preparation can proceed independently of host changes. Stop at a missing owner, frozen contract (integrator CR), or unproven data source. A reproduced audio/data defect goes to qualification separately.

## 1 · Guided routing and actual key signal — A6 · M · Mixer + Astra/controller + engine

1. **Show the resolved input.** Follow Classic `apps/rizzdaw/src/app.rs` into `RenderPlan::device_key_peak(DeviceId)` through a controller read accessor. Feed the existing `studio/fx.rs::choose_key_source` area and `plugins/device_key.rs::view`. Match active plan, owner, device/instance, source ID and tap against the committed edge. Invalidate on swap, reassignment, stop or removal. Distinguish unavailable, assigned/internal detector, silent and live. This is aligned stereo key input, not gain reduction, mono plugin response or channel Duck. **Stop** at assignment-only for any path without a matching measurement; never borrow a strip peak.
2. **Review then commit.** Extend `mix.rs::{choose_add_return,duck_popup}` using `rizz_engine::mix::recipes::ALL` and `rizz_vm::mixer::recipe_targets` as suggestions. Show ordered names, trigger, tap, level, inserts and mute consequences. Follow Classic `apply_routing_recipe`: pin session, document revision, selection and target IDs; recheck `editable_route_track` for all affected tracks. Use `rizzdaw_cli::patch::routing_recipe::apply` → `controller/routing.rs::commit_routing` once. Keep `validate_graph` and rebuild-before-history; retain `set_effect_key` for hosted keys. No per-row commits.

**Tests:** extend `mounted_send_strip_edits_undo_redo_and_reopen` for Drum bus (group + compressor), Parallel crush (Pre −12 dB), Filtered reverb (Post −15 dB), Ghost kick pump (mute existing arranged trigger, Pre 12 dB duck), Kick / bass duck (audible Post 9 dB duck). Reject changed selection, locked track, ninth send, missing trigger, mixed key/send cycle and failed rebuild atomically. Mirror `key_meter_waits_for_alignment_and_does_not_bleed`: muted source, right-only −0.5 at frame 17, 64-frame delay → zero through frame 80, Pre 0.5/Post 0 at 81. Swap source and tap; no stale flash. Repeat `fanout_pdc_aligns_dry_stem_and_keeps_two_wet_clocks_after_reopen`.

**Musician:** predict which kick goes silent, hear the pump, diagnose a silent insert key and restore it. Verify wet master versus aligned dry source stems, not a wet stem sum.

## 2 · AWK01 effects inspector — B1 · L · awknode interactions, Astra host, WS placement

1. **Host transaction first.** [Draft #16](wsp2-pr/awk.md) `InspectorHost` has only `Preview`/`MockHost`. Bind Begin to `studio/plugins/inspector.rs::Snapshot::begin`, keep Sets local, discard Cancel/no-op/late release, call `Gesture::commit` once. Revalidate session, revision, owner, device, class, instance, generation, ParamID, descriptor and old value via `commit_effect_param`/`validate_param`. Isolate pending native edits before a write; capture acknowledged before/after blobs per gesture in existing history. Preserve `poll_plugins`’ 500 ms debounce for native edits. **Stop** if writes, failures or competing changes cannot be attributed and reconciled; a queued Set is not a committed blob.
2. **Replace only the shared row body.** `Inspector::refresh` → `effect_params` → `GenericParam` → AWK `ParamSnapshot` for `parameter_rows` in Plugins and Devices, docked and floated. Reject duplicate banks before filtering. Preserve plugin text, normalized fallback, real stepping, session-local pins, `Snapshot::point_controls` and owner-thread `set_plugin_editor`. No invented units or second inspector. Address the 200 ms refresh before claiming ≤100 ms editor feedback (R-PLUG-03).

**Tests:** extend `focus_survives_readback_but_old_press_cannot_write_after_value_change` and `live_gain_lane_round_trips_history_and_reactivation`. Two commits <500 ms apart → two undos; hold across two quiet periods → one. Escape, failed write, native change, same-ID replacement, bypass, removal, restart and stale lane tick → no stray write/history. Search/pin/page across reorder, then test approved [CLAP](installed-clap.md) and [VST3](installed-vst3.md) instances: editor feedback timing, stopped point write/replace/remove, close, reopen with fresh consent, independent two-instance recall and render. Offline preserves blobs and blocks export.

**Musician:** find a parameter by keyboard, hear each committed change, undo each separately and recover the same automated sound after restart.

## 3 · Forge comparison and modulation feedback — B2 · M · Forge + Shared VM + Astra

1. **Inspect before editing.** Extend `DraftCompare::view` and `studio/forge/{comparison,changes,restore}.rs`. Group/filter by section and stable key beyond the eight-scalar summary; reuse `stops`/`reveal` for live controls. Show removed routes with old source/via/destination, never redirect to Add. Keep an optional session reference distinct from the applied baseline used by `restore`; compare/audition must leave the draft intact. [Standalone inspection](wsp2-pr/forge.md) is a behavior reference only.
2. **Annotate existing controls.** Project `matrix.rs::{travel,depth_summary}` onto matching destinations using actual `stock_mappings`/`factory_rack` bindings. Separate estimated range, signed manual depth, lane override and transient expression. Keep canonical DSP/`ParamBlock`; use `edit_matrix_depth` for lanes and `editor.rs::apply` → `start_forge_edit` for drafts. **Stop** on stale slot/source/via/destination or automated reroute. Defer paired filter movement until both controls can roll back together.

**Tests:** extend `changed_controls_reveal_draft_sound_and_matrix_without_publishing` with nine scalar changes, removal and slot reuse. Reveal ninth, restore one, A/B, cancel, repeat and Apply once. Re-run `physical_travel_uses_polarity_via_overrides_and_destination_taper`, `matrix_depth_is_revision_checked_undoable_and_portable` and `live_factory_replacement_follows_custom_oscillator_mapping`; test ± depth, linked cutoff limits and cancelled pair. Compare reopened MIDI playback and print over the same bars.

**Musician:** locate what changed by ear and by name, explain which mapping moves a control, restore just that value and retain the rest.

## 4 · Editable examples — B3 · M · Content + CLI + Welcome/persistence

1. **Choose one study.** Review rights, feature needs, size/time limits and reference/media digests. Generate offline with same-pin CLI, e.g. `python -B examples/forge-performance/replay.py "$RIZZDAW_CLI" "$FRESH_DIR"`; retain refusal cases and select `fw289-low-end-duet.rizz`. The 65 files are source material, not a factory bank. Expand individually to Tidemarks, Northbound Static and Low Lantern; keep Paper Satellites a lesson and [first play](wsp2-owner-session.md) independent. No script execution in Studio.
2. **Launch a working copy.** Extend `welcome.rs::demo_projects` with approved local entries. Use `controller/collect.rs::collect_copy` semantics on the verified reference in isolation, including backing media. Collect leaves the source active: explicitly offer the verified copy via `request_open`/`Transition::Open` and dirty guard. Show its path. Keep `startup_demo` fallback. **Stop** on missing rights/media, unsafe path, collision, failed verification or stale session. Package membership requires separate approval.

**Tests:** extend `night_market_from_click_to_reopen` and `independent_movable_copy_keeps_unsaved_mix_and_opaque_data`. Fresh extraction away from checkout, read-only reference; try cancel, interrupted copy, missing WAV, repeated launch. Check original hashes and existing edits. Move copy, hide originals, cold-open, edit a note and Forge sound, save, restart, compare same-range redo/reopened master and supported native stem frame counts/onsets.

**Musician:** open, play, make a variation and find it again without source tools or relinking; replay the untouched reference.

## 5 · Unbound Shared components — B5–7 · M/L · Shared + named host owners

Review the [six `workspace_ui` modules](wsp2-pr/shared.md) separately. Phase 1 adds missing discovery to existing hosts; phase 2 requires real data and edit ownership. Leave a module unused where native behavior suffices.

|Phase · owner|Connection and boundary|Mounted test → musician outcome|
|---|---|---|
|1 · WS-MODEL, M|`surface_picker::matches` → existing panel catalogue, `workspace/placement.rs::{open,finish}` and tabs. Offer legal destinations only.|Search alias, split, float, reveal again, redock, restart → one panel; stale layout or Escape leaves placement unchanged.|
|1 · Arrange, M|`drop_overlay::target_at` may paint hints from `art.rs::browser_file_drop_target`; recompute on release before `start_file_import`/`apply_drop`.|Lane, ruler, blank area, resize, project switch and cancelled drag → keyboard import and valid drop agree on track/time; invalid drop imports nothing.|
|1 · Forge, M|`mod_routes` contributes inspection only to §3. Retain Matrix `populate`, `cycle` and guarded depth writes.|Reorder/reuse slot during drag → no wrong-route change; hear signed movement after a valid commit.|
|2 · FX/DSP, L|`MultibandHost` → `fx.rs::multiband_layout`; reconcile `clamp_crossover` with DSP bounds before gestures. Require bounded, device-bound reduction readings.|Drag both crossovers through each other; low-only tone, solo, bypass, swap → ordered bands and only verified reduction. Repeat `low_band_compresses_at_set_ratio_with_stereo_link`.|
|2 · FX/DSP, L|`TransferHost` lacks a bound wavefolder. Require DSP-supplied analytical curve and separate fixed-experiment capture.|Sweep −1…1, compare each mode to its own fixture, remove one dataset → empty mode, no substituted curve; musician can identify the measurement.|
|2 · Instrument, L|`ArpLaneHost` needs an actual sequencer clock, persisted step IDs and pitch/gate transactions. Pattern, Notes and LFO steps cannot stand in.|Edit pitch/gate across loop wrap, cancel a drag, reopen → playhead follows sounding step and rendered note timing matches the edit.|

**Stop** without these dependencies. Keep `musician_flow`’s existing template/blocker adaptations and native Loop; no second onboarding or sequencing system.

## 6 · Accessible keyboard navigation — A3 · M · Shared + WS-MODEL + Studio input

1. **Define scope once.** Reconcile `bin/studio.rs::{studio_key_capture,studio_key}` with `commands.rs::{shortcut,State::results}`. Preserve `Tx::text_focused`, IME/clipboard, modal/menu and native editor ownership. Show how to leave Browser search: Escape to a named non-text stop, then Ctrl+K (Cmd+K on Mac). One event, one owner; no second shortcut map.
2. **Restore the exact member.** Apply `navstop` behavior selectively via Browser `rows_key`, Notes `toolbar_key`/`grid_key`, Forge dock and placement return. Tab/Shift+Tab between composites, arrows within; expose active descendant, name, value, disabled reason and visible focus. Restore window, panel and member by stable identity after cancellation or overflow; fall back to the owning group if removed. **Stop** on focus traps, silent loss or underlying action.

**Tests:** extend `text_focus_keeps_window_shortcuts_out_of_browser_and_palette`, `the_whole_editor_costs_exactly_two_keyboard_stops` and `menu_cancel_preserves_maximized_editor_and_returns_to_menu_button`. Without clicks or forced focus, type `lead one`, select/paste, Escape, palette, cancel, traverse Notes inline/overflow, dialog, grouped float and native editor. Compare scripted and physical keys at 100/150/200% with Windows UIA; assert announced member, visible ring and unchanged transport, selection and history. Check Space, Delete, undo and shifted physical digits in each scope.

**Musician:** complete search → command → edit → cancel → resume on the intended control entirely by keyboard.

## Verification contract for a future approved tree

Existing test names above are anchors; extensions are proposed. From repository root, use each name as `FILTER` and require actual discovery. Run installed/ignored probes separately per linked runbooks. For each persistent edit verify cancel preserves redo, undo/redo restores exact state, save/cold reopen retains unrelated data. Use fresh profiles, primary and floating surfaces and monitored listening for sound claims.

```sh
cargo test --locked -j1 --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental "$FILTER" -- --test-threads=1
cargo test --release --locked -j1 -p rizz-engine --test j7_routing --test key_meter --test vst3_key_routes --test rt_safety -- --test-threads=1
cargo test --locked -j1 -p rizz-dsp low_band_compresses_at_set_ratio_with_stereo_link
cargo test --locked -j1 -p rizz-persist --features fault-injection
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1
```

Repeat the [full feature and platform matrix](wsp2-promotion.md) on the selected tree. Preserve [SPEC](../SPEC.md) §§2–4 and 6: one document/history, no callback allocation, deallocation, locks, panic or I/O. Record commands, revision, feature set, failures and unverified native cases separately. No runtime evidence claimed here.
