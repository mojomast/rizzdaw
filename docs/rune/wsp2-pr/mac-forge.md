## [#12](https://github.com/mojomast/rizzdaw/pull/12) · Mac Forge VST3 — keep isolated

**Owner: Mac/Forge VST3.** Preserve both fixes in the standalone adapter. Do not merge `task/mac-native-forge` `9d08adbae` (tree `de0379212`) into Studio C `d39538b44` or replace [#6](https://github.com/mojomast/rizzdaw/pull/6) `58928671b` with it. The reconciled alpha already carries both patches. Native qualification remains open.

### What actually changed

`git merge-base e2ce5f7df 9d08adbae` gives `3dcc0c70a`. Base `task/macos-forge` advanced independently: `e2ce5f7df` updates only `docs/handoff/forge-macos-bootstrap.md` with Linux regression and digest instructions. Keep that update; its apparent reversal in a tip-to-tip diff is absent from `git diff --name-status e2ce5f7df...9d08adbae`. Exactly two files under `plugins/forge-vst3/` changed:

* `src/editor.rs`: `538cc4f30` exempts macOS unit tests from the `EditorView::on_ui_thread` main-thread predicate, retaining creator-thread identity. `NativeWindow::create_child` still requires `pthread_main_np`. `9d08adbae` reconciles an `onSize` received synchronously during `addSubview:`: `attached` publishes the child, then resizes outside the mutex. Mac `setFrame` swaps under lock and releases the previous `IPlugFrame` after unlocking so host release can reenter. Other platforms retain run-loop registration.
* `examples/mac_host.rs`: `9d08adbae` extends `exercise` to reject double removal and drop a reattached view on main without `removed`, checking its sibling survives.

`git cherry` finds neither patch in C or #6. #6 forked at `12ec8f6be`; taking #12 alone loses later X11 grab/text and packaging changes. `git patch-id --stable` pairs `538cc4f30` = `336a58ffc` (`d90001c09`) and `9d08adbae` = `fff58f371` = `8a7d1ac4d` (`25ea9455d`). `task/forge-mac-review` lacks the test exception. `task/forge-alpha-source` `d8bafeb94` reverses patch order but matches both blobs (`b8662cdd1`, `529580d47` respectively). Adapter differences: `package.py`, `src/{native_view,tests}.rs`, `scripts/architecture_pcm.py`, `tests/{architecture_metrics.py,portable_pcm.rs}`.

### Reachability and proof limits

Inherited `examples/host_windows.m` supplies two AppKit windows and a CFBundle. `mac_host` loads `Contents/MacOS/Forge`, calls `bundleEntry` → `GetPluginFactory` → controller `createView(kEditor)` → NSView attachment. `src/native_view/macos.rs` bridges `native/editor.m`; removal or final drop disables callbacks, invalidates the timer, removes the monitor and child before `bundleExit`. The 16-cycle probe checks logical sizes and subview counts. It neither forces nested resize/frame release nor verifies pixels, off-main teardown, audio or state.

C lacks `plugins/forge-vst3`. Rune `experimental/rune/src/studio/forge/editor.rs::open` reads native-slot `patch_json`; `forge-apply` invokes `apply`. DSP `forge/params.rs` matches #6/#12 (`efb3fc88`); oscillator and voice code differ. All three share `rizz-plugin/src/vst3.rs::module` (no Darwin bundle), `rizz-plugin-clap/src/vst3/module.rs::Binary::open` (unsupported there), Windows-only native editor and `state.rs` component/controller chunks. Astra must assess #13 discovery/loading separately; NSView hosting still needs implementation.

Adapter `controller.rs` routes `getState` to save and `setState`/`setComponentState` to restore. `src/tests.rs::portable_state_fixture_matrix_matches_live_behavior` checks 352 byte round trips and 15 rejections preserving bytes and subsequent audio. These in-process checks cannot establish installed-host recall.

**Next:** Freeze reconciled `336a58ffc`; record signed bundle hashes and arm64/x86_64 runs, force both reentries, verify actual child bounds, unload, then save/reopen an edited sound and compare parameters and render. [Recorded report](../wsp2-deliveries-platform.tsv) cites arm64/universal packaging, 26 adapter tests, 129/129 exact Mac repeats but 129/129 Linux differences. Shared-runtime captures bypass the editor. RE/DSP should follow `d8bafeb94:docs/handoff/architecture-pcm.md` for timing, gate, tail and spectral residual review before claiming equivalence. Local Git inspection only; no builds, native runs or raw evidence review.
