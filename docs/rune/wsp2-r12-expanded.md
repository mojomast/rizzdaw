# CP4c · coordinator expansion and Granular decision

[CP4c identity and harness hashes](wsp2-r12-admission.md) · [remaining work](wsp2-r12-after.md) · [RE1 build start](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7995394044) · [RE2 CP3c](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7995590352).

## Coordinator selection on `3e3f2dee5869ec1e6aa4ce6608c227350a7b35fa`

Discovery: 516 library (21 ignored), 1,127 Studio (8 ignored). Select every non-ignored exact name under each namespace below. For each suite use one separate private profile, `<retained harness> --test-threads=1 --exact <sorted names>`. Match every reported name to the requested set. Clean triple and both lock digests checked before/after. All cases accounted for. No external fixtures, microphone, hardware timing or ordinary release application verdict.

|Harness|Suites and counts|Pass/run|
|---|---|---:|
|Library `controller::`|collect 12, recovery 17, save 13, relink 1, generated 7, routing 10, plugins 16, audio 18, forge 44, drums 23, automation 4, mix 11, export 49|225/225|
|Studio|grain_panel 50, collect 4, relink 2, welcome 38, drums 16, routing 11, plugins 18, commands 21, fx 23, keyboard_ownership 9, output 23|214/215|

**439/440**. Earlier 42 exact cases overlap by 29; combined **452/453 unique**. Protected receipt copies rehashed; 24 transcripts in lexical harness-suite order, 96,354 bytes, SHA-256 `407fde6c87d93267f1c5e2095c05356f772862e377b1d34de16ab95cbfbea187`. Excluded 29 ignored cases across discovery, including controlled timing, opt-in plugin integration and bridge probes; remaining unselected cases are unassessed.

Studio plugin suite exit 101: `plugins::inspector::tests::mounted_point_actions_fit_beside_or_below_the_value_and_explain_blocks` at `studio/plugins/inspector.rs:855`. A blocked status was present but a `param-lane-` node remained after one frame. Determine whether a retained node is actionable before claiming a write or an accessibility defect. [Requested release replay](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7995812177). Both CP3c drum failures passed on CP4c locally. Preserve separate independent results.

## Granular · #24, #40, #92

[CP2 independent first use](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7994309548) established that ordinary audio and a clip trim survived a second process. The phrase, loaded source selection and settings did not. CP4c's 50 mounted Granular cases passed. A separate [test-only branch](https://github.com/mojomast/rizzdaw/commit/db892c7d1087664bf236cab31f4d35ce81221a6c) exercised Save As → reload → Collect → move → original directory offline → fresh in-process reopen. The generated source and printed WAVs were byte-identical, clip IDs and placement survived, decoded print was non-silent and identical in all channels at the same rate. Reloading the source opened the full span with default texture, empty phrase and unprepared keys. Both source and print were referenced by arrangement clips. No orphan-source retention claim.

Studio test SHA-256 `47c11537e9a01c3346e0f99b66b7a890e0bb14f0e9dd0f5efbecd495ec6eb227`, 224,046,904 bytes. `grain_panel::instrument::tests::collected_grain_print_moves_with_source_but_not_live_recipe` and `printed_wav_imports_from_family_folder_at_captured_playhead` each passed once. Receipt SHA-256 respectively `114d1bd21c97f5bce0c62971da22c53aa790ed829e0559d1660aa18e4fd4924d` and `5811273bf2e858622c1f89e35c06feb017341c773e817f39fe1955b49f8fd180`.

### Owner decision requested · extend [R12-A](https://github.com/mojomast/rizzdaw/blob/334a9d8b2/docs/changes/CR-draft-R12-A.md)

Approve an optional, versioned recipe associated with an immutable print take in the shared project, with the verified WAV authoritative. The test-only probe uses in-memory values. No project writer, new dependency or live scheduling contract is proposed for CP4c.

1. Retain the existing `GrainSource` media ID, content digest, rate, channel count, frame count and native half-open crop. Validate against both source length and editable clip span. Count recipe sources as Collect/recovery dependencies even after removing the source track. Resolve by verified media identity, never filename. Missing or substituted bytes disable re-editing; preserve print playback and allow explicit verified relink.
2. Store typed tokens including velocity, rests and trailing rests, plus validated scheduled events, render rate, tempo/timing basis and placement tick. For MIDI include donor track/clip and revision digest plus the frozen event snapshot. A changed or missing donor offers the snapshot; only explicit refresh reads the donor. Enforce existing note, duration and memory bounds.
3. Snapshot the actual size, density, pitch, position and spray. Version the renderer and any deterministic seed. Preserve optional performance bindings by stable musical target, source kind, channel, controller, range, polarity and curve. Keep unsupported bindings inactive. Exclude hardware IDs, monitoring, held keys, device routes and prepared audio buffers. No implicit automation or live performance.
4. Bind provenance to print media ID and digest, originating clip/take ID, renderer revision and recipe digest. Clip moves/trims do not rewrite historical source or settings. Explicit reprint verifies inputs, writes a unique new take and commits one undoable document edit only after readback. Cancel, conflict or failure leaves the old clip, audio and history intact.
5. Legacy prints stay ordinary audio. Preserve unknown revisions opaquely or refuse destructive writes. Decide minimum reader/writer version and safe older-reader behavior before schema adoption. Require save interruption, recovery, moved and wrong media, deleted donor, custom mapping, reprint PCM, undo/redo and export tests. Live scheduling under #89 is independent of this storage decision.
