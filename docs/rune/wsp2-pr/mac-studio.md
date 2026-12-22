## [PR #13](https://github.com/mojomast/rizzdaw/pull/13) — Mac Studio against `d39538b44`

**Keep the selective port. Require native Mac qualification before release.** `git cherry d39538b44 db39b66d5 0baab77ec` reports six unmatched commits, but Studio already implements stronger variants. From `0baab77ec`, Darwin host/WAV work `f73574f97`, lock alignment `1b4ebaf6a`, Studio/staging `ea29d280f` and dependency cleanup `ff0e4bff0` form `task/macos-studio`. `task/mac-native-studio` adds `0db6f6e31` and `db39b66d5`. `git patch-id --stable` confirms Astra’s adaptation `df3889d95` = landed `1c847cd85` = `43cfce508`. Paths below start at `experimental/rune/src/`; Studio files are under `studio/`. These are default binary paths, independent of `workspace-experimental`.

### Titlebar and shortcuts — Studio UI owner

`db39b66d5` reserved `76 * density` for traffic lights. At target, `bin/studio.rs::view` applies remembered `ui_zoom`; `art.rs:763` mounts `menus::bar`. Both bar and overlay hit-testing use `menus.rs::trigger_rects`: `76 / zoom` keeps 76 native points on Mac; elsewhere `8 * density`. Tight widths shorten Commands. `zoomed_titlebar_keeps_clearance_and_scrim_switches_menus` checks File→Edit at 0.5/1/2×. Verify actual controls, Help/Undo overlap and drag behavior at minimum size and Retina scales.

`ea29d280f` plus `db39b66d5` informed `commands.rs::{PRIMARY,shortcut,State::results}`. Authored hints, including menu/context accessibility labels, palette, dock, notes, settings and tour, translate Ctrl+ without rewriting user text or storing bindings. Search accepts Cmd and Ctrl. Pinned Rune `be411453a`, `crates/rune/src/input/key_table.rs::mods_from_keys`, maps Mac Command; `bin/studio.rs::studio_key` opens Settings on unshifted Cmd+, outside Welcome without Alt. `commands.rs:922` exercises synthetic search/dispatch. Correct remaining literal Ctrl hints (`browser.rs:2654`, `ideas.rs:390`, `notes/batch.rs:388`); test physical chords and text focus.

### Close versus Quit — Studio lifecycle owner

Independent `f72f0b13e` routes `studio_key_capture` Command-Q and File Quit through `session.rs::request`. Native close/quit callbacks registered at `bin/studio.rs:1917–18` defer active path entry, pending takes/editors or busy output, prompt for dirty history/plugin changes, and flush layout on acceptance. Grouped float preservation `51dcc897b` = `dae5e6187` has `float/group.rs::quit_preserves_group_even_when_legacy_flags_are_reset`.

**Persistence gap:** `session.rs::proceed` calls `tx.close_window()`/`tx.quit()` without flushing. Rune `el/tx/{window,quit}.rs` documents request-hook bypass; immediate File Quit or confirmed Discard can miss debounced layout changes. Flush approved exits explicitly. Exercise red button, Cmd+W/Q, Dock Quit, Cancel/Discard/failed Save and cold float restoration.

### Bundled projects — Mac platform owner

Welcome boot and failed-open fallback call `welcome.rs::startup_demo` → Mac-only `macos.rs::prepare_bundle` → `publish`. Successful explicit/last-project opens bypass preparation. From `Contents/Resources/examples`, stage Night Market and optional Afterglow JSON plus regular WAVs using fresh writable files; rename into Application Support `RizzDAW-Rune/Demos-<version>`. `DEMOS` feeds startup and Welcome cards. Unlike `ea29d280f`, retain `link.rs::AppPaths::local` XDG/HOME preferences, recents and pairing. Existing copies are never refreshed; validation checks directory and Night project, not every WAV. Test incomplete caches, concurrent Finder launches and upgrades without overwriting musician files. `bundled_demos_keep_relative_media_and_sibling_saves` checks republish, reopen and WAV bytes.

### Save As and portability — Studio persistence owner

`0db6f6e31` = review `6bd3fbb11`; `git diff 0baab77ec db39b66d5 -- experimental/rune/src/studio/session.rs` adds only comments. `save_current` without a target, Cmd+Shift+S and SaveAndContinue all reach `save_options` → `dialog_directory`: keep the source directory for relative media; only New defaults to project home. `9c7143113` = `bb7041cef`; `ce6f7aa4c` adds manual fallback. `session/path_entry.rs::Ticket` rejects stale chooser/session/prompt/revision/source.

`controller/project.rs::publish_generation` hard-links a staged `.rizz` under a new sibling name. `controller.rs::finish_save_as` (`730ba95c8`, `7b2bcd754`) verifies snapshot and digest before switching source/clean state; a verified copy can lack in-place overwrite permission. `session.rs::publish_as` dismisses the old recovery offer but retains its checkpoint, flushes recents and continues only when clean. Exercise `dirty_close_save_as_completes_and_continues` and `controller/save.rs::save_as_replaced_before_adoption_keeps_dirty_original`; verify native chooser cancellation, hard-link failure and cold reopen with both demos.

For relocation retain File → Collect (`b70ecf3a0`, `75f2a2e00`, `38e336e58`): `collect.rs::collect_into` → `controller/collect.rs::collect_copy` exports a movable snapshot without switching sessions. Reproduce `pending_drum_print_retries_moves_and_reopens_alongside_imported_audio` on Mac. Review-only Linux import journey `24f11b073` is superseded by `5dbfe5dde` (`journey.rs:428–458`, Files → System and asynchronous decode polling).

**Mac platform owner:** Darwin WAV guard `d14bcbe09` matches `ff0e4bff0`’s `apps/rizzdaw-cli/src/agent/edit/audio/sibling.rs` exactly. Verify regular, linked and FIFO inputs natively. Review `tools/studio_macos.py` staging and `crates/rizz-plugin-clap/src/vst3/module/darwin.rs` lifecycle separately; neither shipped in this target. The UI port does not establish signed packaging or Mac plugin support.

Source audit only. `docs/rune/wsp2-deliveries.md` reports six isolated checks and 42 WAV comparisons; neither these nor older PR menu results qualify this target. No builds or tests run.
