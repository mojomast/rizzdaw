# Linux parallel assignments · S1

Each packet includes these rules and the [conflict register](s1-register.md). [Project 1](https://github.com/users/mojomast/projects/1/views/2) controls dispatch. Orders below authorize slices of existing issues only, including test-first work where full adoption is blocked.

|Key|Authorized remote branch in mojomast/rizzdaw|Exact start|
|---|---|---|
|C|`task/astra093-r12-cp4c`|`3e3f2dee5869ec1e6aa4ce6608c227350a7b35fa`|
|S|`task/astra093-s1-base`|`d10308dd8227fe53a1600a9aa95902d37e583746`|
|G|`task/astra093-r12-grain-v1d`|`1f3381e9e83cfad897537c1b3a5fb330f7f160b3`|

1. On your Kyle-provisioned Linux host verify remote SHA, ancestry, locks and toolchain. ACK issue, role, base, branch and first task in one sanitized receipt. Use a fresh worktree per row, `task/s1-<role>-<id>` (lowercase); never branch from a floating tip. C and G are read-only qualification; put necessary test-only probes on isolated children and distinguish their evidence. Private target/cache and profiles per host, separate G evidence; one heavy build per machine. No new sessions.
2. Standing authorization: proceed in order, skip blocked or duplicate work with a precise receipt and pick the next independent row immediately. Alert Astra at three actionable rows left. No implicit dependencies between rows. Where baseline already works, deliver the missing adversarial regression and evidence instead of another implementation. Shared boundary needed? Return a failing reproduction and proposed interface; continue elsewhere. No schema, pins, new engine contracts, main, distribution, cleanup or host-wide changes. No private media transfers, capture, plugin acquisition, AWK or upstream edits.
3. **Every row:** use production paths, a success and refusal case and related existing regressions. For edits show selection, lock/stale protection, one undo/redo, cancel and cold reopen; compare actual rendered PCM/timing for musical changes. Verify real pointer, keyboard, accessible state, compact layout and input precedence on new UI. Protect originals. No mock acceptance. For RT changes review bounded work, allocation/free, blocking, lifetime, failure and off-thread destruction. No listening inference from null audio.
4. Use Rust 1.100.1 and `--locked`; Studio manifest `experimental/rune/Cargo.toml`, features `workspace-experimental,manifold-experimental`, `--lib` or `--bin studio`; engine `-p rizz-engine --test <target>`. Select `cargo test --no-run --message-format=json` artifacts by target/profile, reconcile `--list` and `--ignored --list`, run discovered names `--exact --test-threads=1`, reject zero matches. Use genuine non-test Studio for user journeys. Reuse verified artifacts only on identical input. Preserve attempted and failed evidence.
5. Commit per behavior with issue reference; push only your own topic, no rewriting. After each row or immediately on a failure report issue, exact base/head/tree/parents, clean pre/post, lock digests, command/features, fixture digest, artifact identity/hash/bytes, counts, expected vs observed, limitations, next ID and conflicts to Astra via the issue. Retain raw logs, evidence and independently byte-checked protected copies locally. No private paths in posts. Astra serializes board changes and reviews each increment for independent replay and integration. No worker self-approval or issue closure.

## RE1

All C, #35 on PR #9, read-only. Start with [outstanding follow-up](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7997936918). Reuse preserved ordinary Studio `bccac221c6f484ca19780b2487f5b10c58c295ce35a43ff174f04eff2ea2d956` (98,561,144 bytes) and positively matched test binaries. Reconcile existing receipts before new runs. Report critical findings immediately. Release the slot on Astra's admission signal; do not brief or coach the assessor.

|ID / issue|Surface and prerequisite|Required outcome and replay|
|---|---|---|
|Q1 #35 #20|Devices, dock and full page, fresh vs pointer entry|Identify actual focused descendant. Compare Perform global Space vs focused `forge-enabled`, stop, single Return toggle and readable bypass at 1280×720 and 1440×900; include clipped hint and Matrix navigation.|
|Q2 #35 #21|Authorized expendable evaluation copies only|Show Project Browser and arrangement resolve the same recording before and after save/quit/reopen, verify source identities and masters. Exclude ambiguous relocation; report absent access immediately.|
|Q3 #20|Gold Finch E4, fixed phrase and seed|Measure unchanged repeat floor against cutoff change; give per-destination matched PCM deltas for both cutoffs, both positions, both levels and glide with audible oscillator and legato fixtures.|
|Q4 #20 #31|Forge patch and Matrix|Reconcile Apply/undo/redo, manual override, automation, stock, reversed/custom mapping, bypass and explicit preset replacement. Compare stored bases, ownership and audio after cold reopen.|
|Q5 #20|Same Forge fixture|Compare live callback, print, offline and reopened playback under identical timing; quantify residuals and note unobservable paths.|
|Q6 #140|Studio drums tests|Discover and reconcile `track_keys_skip_audio_and_find_the_overlapping_variation_without_seeking` and `channel_actions_preserve_an_uncommitted_mixer_wheel_preview`; run only missing names.|
|Q7 #140 #27|Rack + Mixer ordinary Studio|Use actual available Copy/Variation actions. Check independent destination, undo, velocity, preview commit and stopped vs playing meter behavior, no transport jump.|
|Q8 #21 #35|Disposable generated project; isolated profile|Recover a newer unsaved edit without overwriting saved bytes. Verify recovered edit, ordinary reopen and finite correctly labelled master/stems; reuse previous delivery receipt where equivalent.|

## RE2

All S. Own `crates/rizz-engine` internals and Rune `controller/audio` probes only. Start E1 with [mixed callback procedure](https://github.com/mojomast/rizzdaw/blob/0cf045365/docs/rune/rw26-callback.md) adapted to S. No public contract, DSP semantics or UI edits. Require repeatable baseline and post-change distributions, allocation guard and implicated engine suite for fixes.

|ID / issue|Boundary and prerequisite|Required outcome and replay|
|---|---|---|
|E1 #32 #186|`mixed_callback`, 48 kHz release, unloaded host|Locate 256-frame service misses: separate steady, swap and teardown; compare wall vs thread CPU using external/test instrumentation, p50/p99/max, misses over 5.333 ms and heap events. Preserve 128/512 controls; don't infer hardware underruns.|
|E2 #32 #186|`engine`, `handle`, `rt_safety`|Avoid callback destruction under full retirement and holding-slot saturation. Measure retained peak and drain blocks after consumer resumes; prove newest plan and off-thread frees.|
|E3 #32 #187|`engine`, `render`, `plan_queue`, `plan_receipt`|Keep playable processor across skipped add/edit/remove and command pressure; check unique ownership, acknowledged generation, output continuity and bounded recovery after rejection.|
|E4 #33 #118|`rt`, `render`, `routing_keys`|Characterize key release through compatible swap vs bypass/retarget/seek using known impulses and silent decay. Compare detector input and gain reduction separately. Provide test-only provenance trace; no inferred engagement or UI feed.|
|E5 #118 #33|`routing_keys`, existing detector modes|Verify external Pre/Post mute, filtering, hold and hysteresis with stepped key; measure attack/release frames and reduction against internal and bypass controls. Report unavailable identity/freshness fields.|
|E6 #119|`plan`, `render`, `routing_time`|Keep dry, return and key aligned through loop, seek and swap. Compare impulse offsets at 1/64/97/512 frames and offline reference; require no stale compensated tail after seek.|
|E7 #116|`render`, `routing_sends`|Check eight distinct compensated sends, Pre/Post changes and wet order under automation; verify ninth refusal leaves output unchanged and steady callback allocation-free.|
|E8 #117 #119|`mix/graph`, `routing`|Reject a nested group feedback path containing a control edge; compare pre/post graph identity and PCM, then confirm valid parallel group paths still align at master.|

## PRODUCER

All S. Own Rune `studio` and matching `controller` local modules below. No global keymap, history, media resolver, model schema, monitor or instrument panel changes. Use existing edit APIs, generated projects, mounted regressions and ordinary Studio.

|ID / issue|Boundary and prerequisite|Required outcome and replay|
|---|---|---|
|P1 #140 #149|`drums`, existing Copy/Variation|Make source and destination clear and operable from focused Rack actions. Compare copied notes/velocity, variation isolation, stale page refusal, overlapping tracks and uncommitted mixer wheel tests.|
|P2 #141|`drums`, step strokes|Make fourth-row velocity editing reliable through scrolling. Verify one stroke/undo, retained neighbors, swung attack timing after reopen and cancelled drag.|
|P3 #145|`notes`, group edits|Keep late chord selection visible across zoom and grid change. Quantize/transpose selection only; compare reopened ticks and velocities and reject boundary collisions atomically.|
|P4 #146|`notes`, existing selected-note transaction|Add explicit selection inversion about a disclosed pivot. Preview, reject overflow/collision, apply twice to recover exact pitches; preserve rests, lengths and velocity.|
|P5 #146|`notes`, selected range|Add retrograde within explicit half-open bounds using note ends. Prove unequal lengths, rests, tied starts and inverse; reject partial crossings without history.|
|P6 #148|`edit`, `controller/arrange`|Protect independent duplication of trimmed/faded clips at adjacent boundaries. Compare source digest, fades, alignment, undo and collision refusal; no persistent link format.|
|P7 #147|`automation`, existing lane points|Copy a selected curve segment to a disjoint interval. Preserve manual base and unrelated lanes; reject stale owners and duplicate ticks, compare reopened rendered curve. No recording contract.|
|P8 #149|`pattern_panel`, existing pattern operations|Show precise refusal for stale or printed targets and a valid path to independent variation. Compare original and edited notes, re-commit, undo and cold playback without retargeting.|

## INSTRUMENTS

I1–2 G only, independent evidence and isolated test children. I3–8 S only, Rune `studio` modules below. Never carry G code into S. Keep source identity, verified prints and existing preset format. No scheduler, engine, browser, shared selection or save wiring edits.

|ID / issue|Boundary and prerequisite|Required outcome and replay|
|---|---|---|
|I1 G #40 #89|Recipe recall, isolated ordinary Studio and generated sources|Independently exercise crop, five controls, typed phrase, tempo change, frozen MIDI after donor deletion, explicit reprint and undo/redo. Compare PCM, clip IDs and untouched first take after quit/reopen.|
|I2 G #92|Recipe portability, disposable generated folders|Interrupt a staged Save As before publication; verify last good bytes and recovery. Collect/move, remove recipe-only media, reject replacement and repair verified source; old/unknown recipe must retain printed playback. No general admission relaxation.|
|I3 S #98|`native_part/strings/status`|Explain restore blockers from the real predicate. Test locked, changed backing, extra clip, pending draft and stale revision; restore valid score keeping print and redo.|
|I4 S #99|`workspace_ui/strings`, local Strings panel|Expose saved vs proposed pick position and bow pressure including silent Bow. Compare drag/reset/preset, Apply/Discard, actual attacks and reopened sound.|
|I5 S #82|`grain_panel/sources`, current project inventory|Reach a donor beyond the shortcut list by keyboard search or paging. Test 30+ clips, offline/generated refusal and selection invalidation on project swap.|
|I6 S #84|`grain_panel` crop controls|Make exact half-open crop ends keyboard-editable with native frame readback. Verify one-frame edge/refusal, reset, source replacement and no outside transient in print.|
|I7 S #87|`grain_panel/donor`, existing audition path|Audition a selected MIDI snapshot against current crop without committing. Compare velocity, timing and rests against print; Stop, crop or donor changes retire sound, no new WAV or undo entry.|
|I8 S #93|`grain_panel/presets`, existing bank|Provide safe preset comparison and cancel. Restore all five controls, keep crop/phrase unchanged, retire held keys; verify existing user presets after restart and reject stale selection.|
