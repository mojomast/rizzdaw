# S1 UI wiring audit · 23 December

Source: `0ca0c5982` on the S1 integration branch. Scope: ordinary Rune Studio with `workspace-experimental,manifold-experimental`. Ten Luna reviews, coordinator source cross-checks, prior [UI ledger](wsp2-ui-delta.tsv), and ordinary Gate 4b `f6a695d59` compiler diagnostics. `workspace_ui` is byte-identical between these two revisions. The audit is static, not a new application run. No new behavior is credited from preview tests.

## First integration candidates

Paths below are relative to `experimental/rune/src/studio`. The nine view entry points below were unused in the ordinary build, and no corresponding Studio implementation of their dedicated host traits was found in the audited source.

|Component and source line|Existing path and gap|Decisive check before intake|
|---|---|---|
|`workspace_ui/arp_lane.rs:276`|Pattern pitch data starts empty (`pattern_panel.rs:222`). `SetArpStep` updates it (:365) and preview consumes it (:325). The only `PatternAction::SetArp` construction found in Studio is test injection (:860). `workspace_ui/patterns.rs:528` displays offsets but offers no input.|Use a real pointer and keyboard to set +7 on one hit, preview and append, verify changed MIDI and rendered pitch, undo/redo and reopen. Retain global Gate %; per-step gate requires separate support.|
|`workspace_ui/surface_picker.rs:230`|No combined searchable catalogue of surfaces, aliases and destinations. Tabs, menus, overflow and move commands already exist.|Search by alias; focus an existing floating editor without a duplicate, or open it in the intended group. Preserve dirty drafts and restore focus on Escape.|
|`workspace_ui/multiband.rs:191`|`fx.rs:3579,4564` mounts the band editor. The shared draggable crossover graph has no adapter.|Bind to the existing crossover transaction. Check ordering, drag cancellation, one undo and audio. Leave unavailable gain-reduction readings unavailable.|
|`workspace_ui/portability_collect.rs:177`|`collect.rs:9–48` collects a copy. `relink/portability.rs` reuses path shortening only. Rich media review is absent from that copy flow.|Show verified, changed, missing and ambiguous media before publication. Keep copy and later Open distinct. Do not auto-adopt.|
|`workspace_ui/transfer.rs:126`|`fx.rs:2133` draws a folded waveform. The analytical versus measured transfer display lacks a data provider.|Distinguish an analytical curve from a real measured experiment. Never substitute one for the other.|
|`workspace_ui/mod_routes.rs:270`|`forge/matrix.rs` already edits routes. The compact route list with signed depth and range is separate; this is not rack-owner assignment.|Reuse the same Forge draft, stale-slot guards and Apply. Confirm exact values survive reopen.|
|`workspace_ui/drop_overlay.rs:134`|Arrange already handles Browser drags (`art.rs:1286,2170,2653`). The general file-target overlay is unused.|Show targets only for an actual accepted payload; invalid drop and cancellation cannot change a project.|
|`workspace_ui/panel_drop.rs:171`|`workspace/region.rs:70–107` has real snap geometry, docking and labels. The shared target selector is not mounted.|Compare keyboard target selection with actual pointer drop, including Escape and focus restoration.|
|`workspace_ui/stereo_report.rs:140`|`output/report.rs:10,102–157` uses stereo measurements and a working report. The separate pager/inspect view was a fallback.|Check any missing overload or per-stem information in the existing report before adding a second view.|

## Historical work and rejected leads

Against 219 remote refs not merged into the audit revision, searching added Studio Rust paths absent from the current tree found seven paths: five historical regression/harness files and two preview modules on `task/workspace-chrome-093`. This path-based check cannot detect every change to files that still exist.

* `musician_flow.rs` at `e85daa933f9bf02307e24585f9ad7ea4b51bbbcc`: review independent saved-preset diffs, separate preset recents, template contents and recording-readiness details. Existing Forge draft comparison, favourites, project recents, template creation and loop commands overlap. The preview does not supply persistence or transactions.
* `navstop.rs` at `dc5a5ddd362b29639294d1c61e893c10c2e96d9e`: keep the live roving-focus path. Preview roots and members can both be focusable. Measure native Tab counts before reusing anything.
* Classic `apps/rizzdaw/src/app.rs:444,635,662` consumes mixer edits, plugin controls and Mix Map. Its `Session` implements `UiModel` (`session.rs:908`); the generic controller is insufficient evidence of a false Save. Rune's actual save path is separate.

## Recheck method

Capture ordinary `cargo build --locked --offline --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --bin studio` diagnostics. Check unused `view`, `*_view` and `snap_preview` functions, trace host traits, then inspect alternate views, reducers, intent construction and controller consumers. The prior build reported 30 such unused functions in 28 modules (including `snap_preview`). They do **not** represent 30 broken features. The other 19 modules are `automation_list`, `automation_strip`, `compare`, `console_nav`, `cue_meter`, `eq`, `exact_entry`, `export_issues`, `meter_detail`, `param_list`, `rack_gaps`, `recovery_review`, `route_chooser`, `send_strip`, `strip`, `strip_meter`, `transform_preview`, `transport_header` and `value`. All have other references or shared helpers. Audit parity per workflow before replacing live controls.
