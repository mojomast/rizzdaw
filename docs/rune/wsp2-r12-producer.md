# Producer workflow · Round 12 handoff

[AWK directions](https://github.com/mojomast/rizzdaw/issues/15#issuecomment-7992021041) · [contract review](https://github.com/mojomast/rizzdaw/issues/15#issuecomment-7992257716) · [modular follow-up](https://github.com/mojomast/rizzdaw/issues/15#issuecomment-7992432916) · [installed plugin matrix](https://github.com/mojomast/rizzdaw/issues/137#issuecomment-7992420051) · [retention procedure](wsp2-retention.md).

## Execution order

1. Preserve CP1 execution. [RE2's result](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7990823542) is 58/58 library and 120/124 Studio. [Ordinary Studio build](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7992720581) exited 0, `profile.test=false`, SHA-256 `77ec79efe0b2d5611ce607a6c126c7e5c15c08fb796a4671c327423bffa3ecf8`, 97991208 bytes. Compilation stopped. Physical-event checks remain separate.
2. [RE1 now holds the serial slot](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7992728541) for immutable CP2 `3de569e34`. Keep the unaided narrative separate from directed tests. The three matching development passes do not amend CP1.
3. Frozen CP3 `task/astra093-r12-cp3` is `109193dc6ae76973a78aaac8a2d566eff4396048`, tree `30650c93d5fede6c15e704696aa656aae8472bc5`, parent `752a7474951e046496ea35eede5e0873bbadf9de`. Use a separate authorized lane after CP2 compilation. Validate clean source, pinned Rust 1.100.1, both locks and paired experimental features. Select Studio's release-profile test artifact via Cargo JSON. List all and ignored names and positively reconcile these four exact names once each. Run serially with `--exact --test-threads=1` on fresh private profiles:

```
float::tests::floating_roll_is_inert_during_path_entry_then_resumes_in_place
notes::midi_paths::cancelled_midi_chooser_disarms_stationary_press_and_existing_note_move
notes::midi_paths::midi_chooser_retires_held_piano_roll_draw_before_cancel
forge::editor::tests::forge_access_pedal_return_and_bypass_status
```

Record each parent summary including failures, artifact identity and transcript. Require ordinary non-test Studio confirmation of keyboard focus, late MIDI cancellation, post-dismissal edits, cutoff Apply/undo/render and bypass indication. Keep inspector fixture results, timing and monitored listening separate. The ignored retirement probe needs an isolated timed lane and is not a native deadline measurement.

## Shortcut coverage · #201

`25982b751` navigation registry is a staged mapping model. Current Studio dispatch remains authoritative. Primary means Ctrl or macOS Cmd. Alias swaps are validation cases, not shipped profile controls.

|Context|Commands|Factory bindings|Disposition|
|---|---|---|---|
|Main navigation|Arrange, Edit, Notes, Drums, Output|Primary+1,4,5,6,8 respectively|Registered; searchable hints|
|Main navigation|Notes, Drums, Sampler, Record, Ideas|Alt+1,2,3,4,6 respectively|Registered; first two are aliases|
|Validated alternate mapping|Swap Notes and Drums or unbind an alias|One atomic profile update|Remapped in model tests only; no change to live keys|
|Reserved|Mixer, Devices, Browser, zoom, Routing and float toggles|Preserve current routes|Conflicting assignments rejected; no fallback interception|
|Local owners|Text, IME, modal, menus, performance, floating windows|Context-owned|Local ownership vetoes profile lookup, including unhandled keys; preserve held releases|
|Other commands|Editing, transport, instrument, plugin and application commands|Existing defaults|Outside remapping pool until command-by-command routing review|
|Preferences|Producer and factory selector, search, edit, reset, import/export|Pending|Validate before commit, show collisions, derive labels and dispatch from the same installed map; malformed input must preserve previous bindings|

## Layout and extension boundaries

An optional Producer layout can reserve visual positions for up to eight inserts plus Master if space permits. Empty positions are explicit Add targets only. Never create tracks, mixer objects or routes at startup. Prioritize saved layouts, recovery, explicit open, then a chosen preset. Test compact and mixed-scale layouts and fallback to a reachable editor when sequencing is unavailable.

The first theme contract is semantic tokens and readable states. Declarative packages, fonts, icons, assets and geometry need a versioned, non-executable specification, bounds, asset rights, fallback and dependable reset before adoption. Preserve user layouts and media. Test appearance separately from behavior.

Studio owns chain order, active target and host wiring. AWK owns unchanged #16. Keep full-width scrollable cards as the comparison target; demonstrate collapsed order and bypass, focused keyboard navigation, authentic readback and native-editor parity before replacement. New macro persistence and write acknowledgement require contract review. #134 now also tracks a searchable manager over the existing explicit plugin folder scan, using the same eligible catalog as #131.

## Inventory audit at CP3 · 30 original roadmap rows

- **25 verification candidates:** #82, #84, #85, #88, #95, #97, #105, #108, #110, #111, #116, #118, #119, #122, #124, #134, #141, #145, #153, #159, #168, #169, #171, #174, #179. For #134 this means existing discovery and consent only. Its new manager proposal has no implementation credit. #122 requires a specific comparison of base and automated values.
- **Three partial implementations:** #147 lane editing versus broader recording; #148 independent duplication versus linked operations; #176 master clipping and silent stems versus per-stem clipping diagnostics. Preserve explicit refusals until behavior is approved.
- **Two historical records:** #180 and #181. Proposed consolidation under #42 only after reproducing the examples, retaining archive references and assigning the remaining working-copy and rights checks. No closure approved.
- **Candidate cross-links, not closure decisions:** #24/#40 for Granular, #19 for roll editing, #25 and #33 for routing, #26 and #36 for workspace, #21/#22/#43 for files. A passing journey does not automatically verify every capability referenced by it.

## Development checkpoint after CP3

`f5ba810b4cb3d48c8c718a91d1373ffb579891a1` · tree `fb20a11e1ff815673b734fd0d1bb0a789f71424d` · parent `0c7d3ddd62772574b95c7bdfae12da24e9093c09`. Rust 1.100.1 cached-dependency `rustc --emit=metadata` for the library and Studio test target with both experimental features passed with warnings. `rustfmt +1.100.1 --edition 2024 --config skip_children=true --check` on all 14 changed Rust files and `git diff --check 109193dc6 HEAD` passed. No full application or repository gate result on this revision.

|Issue|Integration|Bounded result and open check|
|---|---|---|
|#140|`0c7d3ddd6`, `f5ba810b4`|Drum-channel navigation, mute and solo, timing feedback, transient Mixer guards. Verify compact layout, one undo, target isolation and no transport seek. Cross-instrument patterns remain future work.|
|#201|`fb6d74db0`|Navigation registry and palette hints. Check actual dispatch before enabling an alternate profile.|
|#130|`3d944779c`, `12a8e54b6`, `c0b46fa35`|Terminal label clearance, selected insert identity and order. External enablement does not claim processor activation. Test compact and full boards visually, including duplicate inserts.|
|#27|`dc73b4511`, `c0b46fa35`|Meter spacing, wheel mapping, Duck Off and targeted built-in insert picker. Focused Return replaces the proposed I shortcut to avoid Inspector and ratchet conflicts. Check real Linux input and other platforms. External plugin selection is separate.|
|#203|`bd13703e1`|Linked stereo preview trim and volume. Opt-in gated RMS, −18 dBFS target, −50 dBFS floor, +6 dB boost limit and −1 dBFS sample peak when normalized. No LUFS, true-peak or listening claim. Check rapid changes, import gain and E5 pending-resolution cancellation before adoption.|

### Isolated numerical evidence

Source `153fd46d502baef4b645bd704a461d4c8cf2950a` · tree `733272159999fb0f023e59d8681d06d110698dc5` · parent `109193dc6`. Checked source and cleanliness before and after. `rustc +1.100.1 --edition=2024 --test -Cstrip=symbols -Cdebuginfo=0 experimental/rune/src/controller/browser_preview/level.rs -o <private-output>`; list and ignored discovery, then each `tests::… --exact --test-threads=1`. Six unique names, six passes, none ignored. Silence, noise, nonfinite input, quiet/loud extremes, transients, stereo, volume, bypass and cancellation included. Executable 915392 bytes SHA-256 `8a0882bdb604f8e4b66466d521e44b8596e2f9c493e629357494e8dad12ce0ae`; transcript 2466 bytes SHA-256 `92dc647d7c587c5d0c2ef9012638c02ee9d546e8153e55acf55644855932a38e`. Independent reviewer rehashed originals and distinct protected-local copies and confirmed counts. No Studio playback executed by these tests.

### AWK host review

[AWK's review](https://github.com/mojomast/rizzdaw/issues/15#issuecomment-7992491780) is source evidence. Prefer local-only previews. Serialize terminal actions per gesture; cancel fences late Sets, but cannot undo a durable commit. Wait for authoritative quantized readback. Native-editor changes supersede stale inspector intentions and must never be overwritten by rollback. Verify restoration after failed state capture, or block the target. Count one history entry for a verified change and zero for cancel, rejection, no-op or duplicate terminal events. The current KickNull installation and authorization are unconfirmed. No installed run is admitted.
