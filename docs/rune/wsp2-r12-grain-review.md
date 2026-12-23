# Granular recipe v1 · isolated review

Kyle approved isolated development under #40/#92. [Baseline and earlier probes](wsp2-r12-expanded.md). The schema belongs to an optional audio-clip field `org.rizzdaw.grain.v1`, carried by existing passthrough. Playback still reads the verified printed WAV. Opening a project never invokes a new render.

## Data and behavior

The take binds schema and renderer revisions, clip ID, media ID, WAV content hash, recipe digest and recipe. A recipe stores:

- `GrainSource` (media ID, digest, native rate, channel count, source frame count, first and exclusive end), original source clip ID and editable frame bounds. Paths are resolved from document media at recall.
- Size in milliseconds, density, pitch, position and spray. A phrase retains the original spelling including trailing rests, or a MIDI donor retains track/clip identity and a digest of the scheduled performance. Both retain the scheduled event snapshot, rate, exact tempo bits and tick. No physical device binding is restored.
- Recall is explicit. The worker verifies source identity before restoring the editor. New prints use a new clip at the current playhead, with provenance attached during import. The source take remains intact. Unchanged phrase spelling recalls its stored clock, while edited text follows current tempo. A saved-rate mismatch requires explicit resolution rather than a silent resample.

## Compatibility result · 77/77 selected cases

Review branch `task/astra093-r12-grain-v1d`, HEAD `1f3381e9e83cfad897537c1b3a5fb330f7f160b3`, tree `562cebf022e6626159651db3a03af8521fc5df62`, parent `d436e925befde20209d89b601672bab61deda16f`. [Schema code](https://github.com/mojomast/rizzdaw/blob/1f3381e9e/experimental/rune/src/controller/manifold/grain_voice/print/recipe.rs) · [mounted and persistence tests](https://github.com/mojomast/rizzdaw/blob/1f3381e9e/experimental/rune/src/studio/grain_panel/instrument_tests.rs). Isolated for owner review before adoption.

Rust 1.100.1, locked offline, `-j1`, `workspace-experimental,manifold-experimental`, `--lib --bin studio` on the Rune manifest. `check --tests` and `test --no-run` exited 0; Cargo JSON SHA-256 `92606ae2f31e0f0f82b35c5e5d5f547f08b268bee1d4c11d5c882514e9eb300b` and `0d6b5281d7e5894f7f33ecc987043f8530ae378e2585b9d102607bdc887f05a9`. Source, lock and clean guards passed. The harness copies and receipts were rehashed and 77 distinct exact names reconciled against discovery.

|Selection|Passed|Receipt SHA-256|
|---|---:|---|
|Studio `grain_panel::` and `relink::`, regular|57/57|`fe9d46dcb833a24bc8428440c3361c4f040d16a43c7c766751b9dbcbdb9080ac`|
|Explicit `--ignored` legacy reader crossover|1/1|`e437a36847255703be88caa9d7b572f2952fd47dfb761c62c6c2350e894b0c6e`|
|Library `controller::manifold::grain_voice::` and `controller::relink::`|19/19|`73d5089570e2eb883dbaadd912e396e50991706554113961349bb2e6809ae671`|

Studio listed 1,133 tests (9 ignored by default), 225,235,888 bytes, SHA-256 `a94f22d4878a10892debfade6b02f240298f02cc849ba2d921905d1b4afba2f2`. Library listed 516 (21 ignored by default), 74,245,024 bytes, SHA-256 `6a44f9374bf7e8965867ce39dfaf582ec36c27adb50b9fde861ef3f9b5584fea`. Use `--exact --test-threads=1 --nocapture` on the selected names. For the opt-in crossover only, point `RIZZ_TEST_LEGACY_READER` at the hash-verified executable described above and run `grain_panel::instrument::tests::grain_recipe_survives_legacy_reader_edit` with `--ignored`.

The older process edited and resaved one opaque take with unchanged metadata and audio. The new reader restored the phrase, crop and controls, then regenerated identical PCM after a legal tempo change. A distinct take was undone and redone. The missing-source case rejected substituted bytes, refused publication after the located source disappeared, and recovered via verified sibling repair without changing the original project. MIDI donor deletion, legacy clips and unknown/corrupt recipe round trips passed. These results cover generated fixtures on Linux. Native application first use, interrupted save and full repository checks remain separate.

### Revision record

- `0d86eefd2`: 1/5 selected cases passed. Mounted editing succeeded; three Save As cases and one collection failed strict document verification.
- `53e9061e9`: 50/55 regular Studio cases passed. The five failures covered collection, orphan source, donor deletion, legacy/future/corrupt data and the existing example phrase. Four publication comparisons failed and one collected copy was refused. The legacy witness was not attempted on this revision. Receipt `9537cf38b2a46bb5a6b4375bafd99fd2990290a92dc5b481362e6901db382e84`.
- `3232ee2f5`: normalized nested recipe fields through the same JSON value representation used by passthrough reconstruction. 54/55 Studio cases passed, including legacy/future data, removed donor, rejected bytes and verified sibling repair. The final test attempted to slow the full-length fixed audio beyond the available recording; the existing tempo guard correctly refused this request. Receipt `17e6506859b9dae05780e227b727a737e60542f22db7707bee4c021b52c89ad6`.
- `d436e925b`: a recipe-only dependency can be offline during ordinary Open. A repair requires all selected replacements to remain available on verified decode. Exercise removal after Locate, followed by restoration and a fresh publication attempt.
- [Review revision `1f3381e9e`](https://github.com/mojomast/rizzdaw/compare/3e3f2dee5...1f3381e9e): verify refusal preserves the same document, then increase tempo legally before recalling the historical phrase. The v1 source and compatibility checks are isolated from the consolidated candidate.

Legacy audio has no recipe to restore. Unknown versions and invalid payloads should survive resaving as opaque metadata with ordinary WAV playback. Missing or replaced recipe-only source audio must prevent recall while leaving the print playable. An offline source still used by an arrangement clip retains the existing project admission rules. Restoring original bytes at the expected location and explicitly relinking to a different location are distinct recovery cases.

Cross-reader check: move a collected project, quarantine original generated files, run a [pre-schema controller](https://github.com/mojomast/rizzdaw/commit/75152e38e) in another process to mute a track and save a sibling, compare opaque clip fields and audio, then reopen under the new reader. Verify edited controls, crop bounds, exact all-channel PCM, independent take identity and one undo/redo. This exercises one preceding reader version; compatibility with earlier releases requires separate evidence.
