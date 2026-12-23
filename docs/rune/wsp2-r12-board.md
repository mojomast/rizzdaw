# Rune Studio 0.9.3 · Round 12 execution board

**Product integration:** `task/astra093-r12-integration`. Every initial lane below starts at F `a2404045f1a708a9da3b524d5e9460e7093d65c1`, tree `01143070286f07d65af94733235cf94de51e3d30`, parent `f8d1aca912007df6f0abb373a929daedf12f4c9c`. The coordinator ledger starts at `c45efe6df1e08f67a43dd4293a1f22debae908ca`. Implementation branches are `task/astra093-r12-<suffix>`; each has a separate checkout. Astra owns integration and checkpoint selection. This board records work in progress, not qualification.

## Starting evidence · 23 Dec 2026 UTC

- [F engineering](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7976660083): 147 selected Studio passes, two original protections and focus corrections verified on genuine Linux release. [Previous register](wsp2-r11-convergence.md) preserves independent artifacts and failures.
- [F independent musician](https://github.com/mojomast/rizzdaw/pull/2#issuecomment-7987505649): 20 bars, 104 BPM, five tracks entirely in Studio, master plus four stems, four earlier productions revised/reopened/exported, 173/173 reference files unchanged. Earlier MIDI-assisted attempt excluded from the original composition. Comparable core 87.5, workspace 82.5. Daily use withheld. Listening unassessed. Preserve original comparison methods and all prior work.
- [Windows F handoff](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7987064308): isolated build, twice-tested card, edit/history, quit and reopen, short export, no confirmed monitored playback. Kyle has exclusive use. No Windows activity authorized here.
- The working Granular print route and the failed discovery are both valid observations. A print from a verified, prepared source does not prove a musician can get there from blank. Separate blank creation, selected-project audio, local import, audition, printable phrase, visible completion and subsequent playback. Test each transition without a developer choosing the initial focus.

## Bounded queue

Each row lists checkpoint, responsible specialist (branch suffix), scope and dependencies, required result and proof, and status. Source is F unless a later pin is specified. No row closes on formatting or metadata alone.

|ID · owner|Owned scope and dependencies|Musician result and acceptance test|Integration / blocker|
|---|---|---|---|
|1 B1 · input (`b`)|Studio key capture, path entries, tempo field|Mounted runtime + genuine focus, Ctrl+A/edit/history keys, IME and dismissal leave unrelated song state intact|Implementing; F native observations requested|
|1 B2 · Astra (`integration`)|Roll gestures at chooser boundary; reconcile with H1|A held drag cannot publish after chooser cancellation. Fresh edit must still undo once.|`5e7970c06` integrated; mounted execution pending|
|1 C1 · Forge (`c`)|Common controls and cutoff; preserve DSP and parameter identity|Pointer/fine/wheel/keys/numeric entry, cancel, commit, save, reopen, measured render difference|Implementing; compare real F gesture before inferring cause|
|1 E1 · storage (`e`)|Controller project saves and recovery discovery|Organize future generations without moving old ones. Exercise failures, containment, atomicity and cold recovery.|Implementing; fail closed on unproven publication|
|1 E2 · delivery (`exp`)|Export controller and Output page|Readable stem target before publication, collision, stale target, cancellation and no-clobber tests|Implementing|
|1 H1 · MIDI (`h`)|File conversion, timing and piano-roll viewport; B2 for path ownership|Preserve duration and velocity, show real length; short/long, multi-track and meter cases, tempo, undo/save/reopen/export|Implementing; engine limits require explicit explanation|
|2 A1 · Granular (`a`)|Grain panel, verified sources and print; F1 entry|Discoverable source→phrase→print, eligibility and output, no fake playback. Mounted narrow keyboard test, real print into correct song once and cold reopen.|Implementing; independent blind pass required|
|2 A2 · independent architecture review|Existing region/persistence/render consumers|Determine what can be reopened and edited without changing schema; identify precise contract gaps|In review|
|2 F1 · Arrange (`f`)|Track entry, menus and palette; coordinate B1 on art|Visible creation, separate Add vs Open, truthful types, pending drafts preserved. Mounted activation/history.|Implementing|
|2 G1 · Mixer (`g`)|Mixer summary and route entry|Find source/send/return at normal and compact heights, verify changes/undo/reopen and rendered consequence|Implementing; actual tap identity required for any level|
|3 D1 · host (`d`)|Studio plugin host and controller only|Reject stale instance, epoch and gesture responses; real readback/rollback and one undo per gesture. Project-owned fixture checks.|Implementing; [AWK01 ownership request](https://github.com/mojomast/rizzdaw/issues/15#issuecomment-7987961099), no changes to claimed paths|
|3 I1 · windows (`i`)|Floating and layout lifecycle; depends on common input policy|Shared editor with no duplicate polling/history, close/redock and focus tests|Implementing; physical multi-display needs later native window|
|2/3 J1 · UX (`j`)|Instrument mismatch and shared context; coordinate C1|Relevant editor and useful empty states. Mounted selection and private rendered before/after on laptop and desktop.|Implementing; render evidence pending|
|K1 · RE2|[F baseline request](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7987961124); capacity before new build|Real field ownership, MIDI dismiss and Forge gesture, retain private before views|Await acknowledgement; no new build yet|
|K2 · independent reviews|Review each checkpoint against F and prior failures before admission|Positive discovery, negative controls and application replays; check document and artifact identity, not notices alone|Queue on each committed slice|

## Checkpoint 1a · development only

`07993549816ee68a8906927bf8c62ddfeffbc0b8` / tree `393ab21cdb0340bf60d43112e769702dc29a5d8c` / parent `5f439d1ebd639f0177404f717cbeeef16deee407`. Pushed and remote matched. Cached-dependency Rust 1.100.1 metadata checks for library and Studio test crate passed in base and paired-feature configurations. An earlier sparse checkout lacked the existing coach module; restored the tracked source in the checkout and reran. No product change for that error. **Hold for runtime results and corrections.**

This table supersedes the initial dispatch status above. All short IDs below refer to commits in this repository or the isolated worktrees. Follow-ups start from the named source unless indicated. Separate authors and independent K2 reviewers; reviewer findings are static unless execution is explicitly recorded.

|Lane / owner|Delivery → integration|Review, next assignment and evidence required|
|---|---|---|
|B1/B2 · input + Astra|`958c8cd3b` → `98c5f4b86`; `5e7970c06` + `13ea4d88e`|K2 caught a base-build stationary release after cancel. Fixed with matching release authorization in all builds. B3 input specialist: outstanding native lifetime, extended modifiers, floating path redirection. Exercise held draw, stationary and moved note, native Escape, IME, Ctrl+A and transport.|
|C1/C2 · Forge|`0cbe1b7b5` → `2c19eb525`|Found preview rebuild could hide genuine cutoff change on release. K2 requires stale second-click, scalar metadata and narrow navigation tests before clearance. C2 in correction.|
|H1–4 · MIDI team|`0a40ab4cd` → `5f439d1eb`|64-bar source support and actual tick display. H2 (`h`): late clipboard and terminal chords. H3 (`h3`): same-cell pointer targeting. H4 (`h4`): reject over-budget synthesis before media publication. All start at H1. Require preserved originals, no orphan WAV, tempo/velocity/undo/reopen/export.|
|E1/E3 · project specialist|`62b9b21dc` → `079935498`; `3ceb69112` staged|Exact sibling backup naming and checkpoint destination protection. E3 adds Welcome/recent labels, source identity and restore information. Compact and relocated-media tests pending.|
|E4 · recovery specialist (`e4`)|From `079935498`, isolated|K2 found the frequent `.rune_` siblings are checkpoints, distinct from exact backups. Managed future generations require matched old/new discovery, verified family and media base, review, repair, Save As, rejection of redirected parents and cold relocation tests. Keep sibling fallback until proved.|
|E2 · delivery|`dfa2f586d` **withdrawn** at `53aff28c1`|Review found final rename can replace a racing empty directory. Retain late uniqueness while giving sets readable project names. Exact named directories require an atomic no-replace directory adapter and race tests.|
|A1/A4 · Granular|`a1d9ba88d` staged|K2 flagged Tab targeting disabled Prepare and pending edits during print. A4 owns focus and handoff; Astra owns async Browser completion/cancellation. Test disabled monitor, retained WAV and no unexpected selection/undo changes.|
|A2/A3 · donor specialist (`a3`)|A2 complete, A3 from F|Editable MIDI donor → offline print fits existing frame scheduling and history. Test trims, duration, velocity, stale source, reprint. Reopening a recipe requires schema approval; live scheduling requires an engine consumer.|
|F1/F3 · Arrange|`a493d90c1` staged|K2 flagged Escape → Tab or arrows bubbling through Add Track. F3 covers both Arrange and Edit pages.|
|G1/G2 · Mixer|`85f4a3ed4` staged|Compact Sends & returns, outgoing/incoming badges. G2 owns selectable incoming routes and stale slot challenge.|
|D1 · host|`65974c732` staged|K2 requires event-based A→B→A invalidation, actual queue failure and separating requested VST3 values from host-quantized values. D1 correction underway. Queue admission does not prove processor application.|
|I1/I2 · windows|`7f27ea5de` staged|Shared keyboard fallback now isolates Arrange commands. I2 must also block floating toolbar and wheel input behind a path draft. Verify fresh interactions after dismiss.|
|J1/F2 · UX|`bf006a1c4`, `bc107c22e`, `80fce53e3` staged|Contextual guidance and explicit navigation; independent review with G1. Compare private rendered views of Strings, Drums and Forge in normal, maximized and pending states.|
|K1 · independent host|F request pending|Operator resumption prompt supplied. No release/executable qualification inferred from local developer checks.|

## Execution receipts and current pins

### 1a · development tests only, `079935498`

Serial Rust 1.100.1 with existing dependency artifacts, scratch output, isolated profile and both features. Verified actual triple and tracked status before and after each stage. No release application built in this lane. Lists compared against ignored names, full-name `--exact --test-threads=1`, no nested successes counted.

|Test executable|Discovery · execution|What it establishes|
|---|---|---|
|Studio `f36b221562e991234275b0f8a1d80e3dfca2900d626af4e3ccadee64f62a9070`, 138644432 bytes|1048 listed, six ignored; **17 passed**, 1031 filtered|Four keyboard owners, four MIDI paths, five modal controls, late bar and tick display, two Forge cutoff gestures.|
|Library `8fa5835160f23706783c39058b87b5cb3c2d85b8808a213686f3057b1da9c207`, 49377648 bytes|489 listed, 18 ignored; **six passed**, 483 filtered|64-bar SMF round trip, reserved destination, contested link, moved backup, bounded names, exact independent backup.|

First library build attempt inherited the isolated Studio test HOME. Rustup attempted to reinstall the pinned compiler there and failed on scratch capacity; no library tests ran on that attempt. Restored build environment and pinned direct local compiler for the library-only retry above. Retain failed attempt and evidence. No application or test outcomes carry across pins.

### 1 · independent verification requested

[Immutable checkpoint 1](https://github.com/mojomast/rizzdaw/tree/task/astra093-r12-cp1) `83a1d4bbddc8e6476b3f16f1ec75870f5a834852`, tree `6ee0593e294bd39cecbf88a3c61e7afc6c486395`, parent `5006ce1a11ffadc2c23f8bca7b3e345ac7522390`. Base and paired-feature metadata passed for ordinary library, controller tests and Studio tests. [Existing RE2 assignment](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7987961124) updated with exact source and stage order. Expected new-test inventory 23 Studio + 10 controller, reconcile against actual discovery. Native verification and independent build outstanding.

- B3 `383a10ead`: separates project tickets and MIDI ownership, includes AltGraph. C2 `5006ce1a1`: binds reset/readout and scalar cancellation to original ownership; retain narrow controls across navigation.
- H2 `46ef1caf7`, H4 `90ab41c4c`, H3 `83a1d4bbd`: late clipboard, terminal chords, preflight before WAV publication, hit targets on exact notes and sustains.
- E3 `8f1557706`, E2b `2d3842f93`: clearer project identity and project-labelled stems, preview of parent and pattern. Late unique suffix retained. No exact user-chosen folder guarantee.
- I1/I2 `88979c02e`, `a7dbd3bdc`: isolate floating editor commands and suspend floating input during manual paths.

### 2a · development

`9946e4ca1c4bb128e393dfdd02f90a6b80c42d6e`, tree `e486c95d5517a4ffcbaa8a93216748e35e90ab88`, parent `62a99f8399686925403e0157e84a48a42a5f3723`. Paired metadata passed for ordinary library, controller tests and Studio tests. No external admission.

|Owners|Integration / queue|Open acceptance|
|---|---|---|
|A1/A4 · panel, Astra · completion|`3286a1442`, `51e1c5b21`, `7d0974880`, `35913ff67`|Source to phrase and offline print; worker slot ownership and instrument guard. K2 challenges post-handoff source changes, inspector drafts and retained WAV identity.|
|F1/F3 · track entry|`0fcd3eb2d`, `97b83bb2c`|Arrange trigger, audio and real instruments, return, explicit editor/tool choices. Verify Escape→Tab/arrows and active print.|
|J1/J2 · UX|`47d7f1b9a` through `e47feaa6e`|Protected drum recipes, Strings and chooser focus. Await full rendered comparisons.|
|G1–3 · Mixer|`3015328e5`, `62a99f839`, `9946e4ca1`|Incoming sends, guided picker, guard pending edits/newer schema and stale folded badges. Require routing render proof.|
|A3/A5 · donor|`b01e98603`, `398455504` staged|MIDI region donor → verified print; include trim/velocity, narrow layout, stale selection and late draft cases.|
|E4 · recovery|`443f6ed82` through `82fc03b7f` isolated, two independent reviews|No promotion without relocation, mixed-family, recovery, repaired media, publication and platform checks.|
|D1/D2 · Studio host|`65974c732`, `a3f23f467` isolated. D2 real snapshot discoverability from that revision.|Test ABA and actual queue rejection; never treat a requested value as a processing receipt.|
|C3 · Forge|From `58762adea`, selective comparison and navigation|Check original restore, Apply/Undo and actual publication in edited patches.|
|K3 · retirement|From `83a1d4bbd`, ignored controlled drain and stop-to-join test|Measure single and saturated queues separately. No native deadline inference.|

### 2a · first execution and corrective ownership

`9946e4ca1` development Studio test SHA-256 `7912df5e9edbd12a1c46f1fea0c3176ab3c8759aa821cf35d8ecc35664aa33f3`, 138917712 bytes. 1084 listed, six ignored, 47 uniquely selected from Studio diff, **41 passed / six failed**, 1037 filtered. Status 101. Keep the six original failures even if newer pins succeed.

|Exact failing leaf|Observation at 2a|Change to verify separately|
|---|---|---|
|`cancelled_midi_chooser_disarms_stationary_press_and_existing_note_move`|New edit did not increase history. The old empty-cell target now belongs to the E4 sustain.|Astra `d8324509e`: distinguish stationary empty, sustain and moved note.|
|`midi_chooser_retires_held_piano_roll_draw_before_cancel`|Same sustain intercepted the intended draw.|Astra `d8324509e`: draw beyond the release and demand a new post-cancel edit.|
|`mounted_grain_print_rejects_unresolved_forge_draft_before_render`|Expected no media folder despite existing Forge backing.|A4 `dcb5938fb`: require unchanged media inventory and bytes.|
|`mounted_grains_load_audition_and_print_from_laptop_and_desktop`|Placed at 0 vs expected 1920. UI variable was not a transport seek.|A4 `dcb5938fb`: seek, wait for real acknowledgement and compare actual placement.|
|`r12_routes_in_default_and_compact_docks_connect_and_undo_without_resize`|Escape reached Arrange rather than restoring bank focus.|G3 `c337c1c52`: scope Escape inside routing popup and check both dismissal levels.|
|`floating_roll_is_inert_during_path_entry_then_resumes_in_place`|Expected lower pitch missing after modal dismissal.|I2 `3de569e34`: resolve real interactive cells and start a distinct wheel gesture.|

### 2b · corrective development pin

`3de569e342d01bd7b75c6cf3d151369da4b8ba61`, tree `f47d89c6a9828bfac077fa1c2aa8b6be6276e9e1`, parent `dcb5938fb919d82f30be442e450f8d441010865c`. Remote matched, base and paired-feature library and both test metadata passed. Includes `64239a7b2`, `570462e27` donor implementation and `0e399e858` capture/inspector checks at async collection, file pin recheck and retained WAV regression. Editable donor stays in its original track; print adds fixed audio. Recipe and live adoption need separate approval.

**Isolated, not included in 2b:** C3 `f60ab248d` route comparison/restoration passed static challenge; K3 `a43e3560a` controlled timing probe needs independent execution. D2 `1a585e41a` parameter search and pins in production Studio needs stale paging, pin focus and accessible-label corrections (D3). AWK01 contributor response, real host processing receipts, rollback and gesture history remain open.

E4 `82fc03b7f` **held** after K2 identified unresolved directory initialization, stage ownership, unwritable marked shelf, redirected leaf and mixed-family review cases. E4 owns fail-closed correction and tests, E5 from the same pin owns media resolution, Browser identity and native name suggestions. No shelf activation in the integration revision. Protect historical generations.

### 2b · mounted PASS, independent challenge pending

[Frozen checkpoint 2](https://github.com/mojomast/rizzdaw/tree/task/astra093-r12-cp2) `3de569e34` produced Studio test SHA-256 `1370c4397b6c901bab12d02b1a6c05d03d41099509150ed14584f90d456c4d81`, 139463888 bytes. Cached development dependencies, test profile, paired features, private profiles. 1087 discovered, six ignored, 50 unique exact names, **50 passed, zero failed or ignored**, 1037 filtered, serial 89.82 s. All six 2a failures passed on this pin. New region and crop cases include MIDI donor selection, a Strings conflict and retaining a readable non-silent WAV without publishing a track after a late crop change. No monitored evaluation. [RE1 independent use](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7988944467) awaits capacity and a separate build slot after RE2.

### 3a · integrated development source

`752a7474951e046496ea35eede5e0873bbadf9de`, tree `8b91a15bcdf2927f2cc46730cfbe629bd67f08f2`, parent `b1a5c2564a09148bbcf276528caf3b9cab3d85ea`. C3 `bb4f877fe`, D1–3 `ca3f6b93a` through `7429bd502`, K3 `b1a5c2564`. First paired Studio metadata failed E0282 on the pin-focus transaction; explicit `rune::Tx` fixed at `752a74749`. Rechecked base and paired library, controller tests and Studio tests: six metadata passes. No execution attributed to 3a. The new search and pins use Studio-owned production snapshots. Contributor UI adoption and transactional processor receipts are still open.

**Queue:** RE2 independent CP1 release execution, RE1 CP2 first-use challenge, E4 managed-storage correction, E5 `970e22013` media-anchor and name tests on the isolated shelf branch, 3a live fixture checks and serialized controlled retirement measurements. With 646 MiB disk, 239 MiB temporary and 169 MiB shared memory free, further coordinator linking is suspended. Use the existing verification hosts. [A decision](../changes/CR-draft-R12-A.md) · [E decision](../changes/CR-draft-R12-E.md).

### Independent CP1 test receipt and follow-up

[RE2 F baseline](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7989798857) reproduced selection leaking after dismissal and during the second tempo press, late MIDI completion after cancellation and cutoff rollback on release. The focused path field itself selected its text correctly. See [#18](https://github.com/mojomast/rizzdaw/issues/18), [#19](https://github.com/mojomast/rizzdaw/issues/19) and [#20](https://github.com/mojomast/rizzdaw/issues/20).

[RE2 CP1 release-profile tests](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7990823542), `83a1d4bbd`: 494 library names (18 ignored) and 1061 Studio names (six ignored) discovered. All 10 + 23 expected additions found exactly once. **58/58 library, 120/124 Studio; four repeatable failures.** Counts exclude the ignored CLI parity control. This receipt establishes test execution only. The floating roll and two chooser cases match the 2a rows above. CP2b development passes have no effect on CP1's result.

- [#28](https://github.com/mojomast/rizzdaw/issues/28) · `forge_access_pedal_return_and_bypass_status` still expected the pre-`2c19eb525` enabled footer. Integration `109193dc6ae76973a78aaac8a2d566eff4396048` (tree `30650c93d5fede6c15e704696aa656aae8472bc5`, parent `752a74749`) checks both presence and absence of the bypass warning and cutoff hint after each toggle. Retains state, history and focus assertions. Test-only change; exact rerun required.
- [#17](https://github.com/mojomast/rizzdaw/issues/17) · isolated E5 `c1b49aa220072d860e6b36dc9cd975ecae3b555a` (tree `f332abd01631804b37683baf38366f2aa68b7c83`, parent `970e22013`) guards Favourite and Reveal against an unverified display path after relocation. Added pending, verified fallback and failure assertions to `recovered_project_row_previews_and_imports_only_its_recording`. E5 predates the E4 writer hold. Do not integrate the branch wholesale. Require the marked-shelf fixture with writing disabled, Windows stage release and replacement tests, and a newer unreadable sibling versus a usable recovery offer. Keep historical generations intact.

Both edits passed targeted Rust 1.100.1 `rustfmt --check` and `git diff --check`. E5 metadata stopped twice on missing sparse checkout inputs (coach, then capture). Local capacity stopped further work. Neither edit has compile or execution clearance. Retain the immutable candidate identities above.

### 10:32 UTC · verification queue and custody update

1. [RE2 acknowledged](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7989040868) F custody, 84 GiB free and beginning the private baseline. RE2 owns the first compilation slot for checkpoint 1. No build completion claimed.
2. [RE1 acknowledged](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7988965380) checkpoint 2 identity. A subsequent operator update reports 30 GiB free, superseding 5.8 GiB. Virtual display and event injection; no monitored listening. [Hold until RE2 releases and Astra grants the slot](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7989155285). Retain all remaining evidence, including audio and renders.
3. [Historical C custody exception](wsp2-qualification-d39538b44.md): RE1 reported loss of the original `rt_safety` and `key_meter` test binaries despite retained hashes and results. No rebuild queued. Require verified independent copies before any future authorized target removal.

## Replenishment and release boundaries

1. **Checkpoint 1:** B/C/E/H. First linked gate on an immutable subset if publication work is still in review. Preserve failing fixtures and exact counts. C2: compare/restore, matrix and mappings with real consumers. E3: project identity, recent/recovery labels and preservation fault cases.
2. **Checkpoint 2:** A/F/G plus contextual J. A3: source/phrase persistence to the supported boundary, background result and navigation. G2: guided routes, authentic sidechain evidence and controlled instrument gain comparisons. Independent operator must demonstrate Granular from a blank project before a walkthrough.
3. **Checkpoint 3:** D/I/J. D2 requires ownership, actual host and verifiable Begin/Set/Commit/Cancel semantics including failed capture and isolated native-editor writes. J2 requires private rendered comparisons at 1280×720 and 1920×1200. K3 covers callback generation and retirement, asynchronous recording and stale import. [Existing reliability evidence](wsp2-r11-rt-boundary.md) remains a separate gate.
4. **Checkpoint 4:** one consolidated source, independent clean release build, GUI journeys, regression controls and separately authorized native testing. Baba receives only the unaided musician brief after admission. Require original GUI work, sound design, earlier revisions, mix/routing/automation, save/quit/reopen, master and stems, comparable R9–R12 assessment. Freeze unaided narrative before directed diagnostics.

**Resource policy:** coordinator 898 MiB before worktrees, 727 MiB before bounded linked checks; swap full. Sparse source, reviews and serialized cached-dependency development checks. Private RAM scratch for bounded tests following capacity and compiler exclusion checks. No local Cargo target or deletion. One heavy build at a time on existing hosts, Rust 1.100.1 locked `-j1` with `workspace-experimental,manifold-experimental`, same renderer, new target/profile, separate disposable copies and empty delivery directories. Guard exact HEAD/tree/parent and tracked status before/after each stage. Keep originals and raw artifacts local; report only sanitized text. Monitor by comment IDs and edit times, including shared-account replies. Protect main, previous launches and published identities.
