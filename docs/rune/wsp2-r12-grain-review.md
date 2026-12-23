# Granular recipe v1 · isolated review

Kyle approved isolated development under #40/#92. [Baseline and earlier probes](wsp2-r12-expanded.md). The schema belongs to an optional audio-clip field `org.rizzdaw.grain.v1`, carried by existing passthrough. Playback still reads the verified printed WAV. Opening a project never invokes a new render.

## Data and behavior

The take binds schema and renderer revisions, clip ID, media ID, WAV content hash, recipe digest and recipe. A recipe stores:

- `GrainSource` (media ID, digest, native rate, channel count, source frame count, first and exclusive end), original source clip ID and editable frame bounds. Paths are resolved from document media at recall.
- Size in milliseconds, density, pitch, position and spray. A phrase retains the original spelling including trailing rests, or a MIDI donor retains track/clip identity and a digest of the scheduled performance. Both retain the scheduled event snapshot, rate, exact tempo bits and tick. No physical device binding is restored.
- Recall is explicit. The worker verifies source identity before restoring the editor. New prints use a new clip at the current playhead, with provenance attached during import. The source take remains intact. Unchanged phrase spelling recalls its stored clock, while edited text follows current tempo. A saved-rate mismatch requires explicit resolution rather than a silent resample.

## Review boundaries

### Revision record

- `0d86eefd2`: 1/5 selected cases passed. Mounted editing succeeded; three Save As cases and one collection failed strict document verification.
- `53e9061e9`: 50/55 regular Studio cases passed. The five failures covered collection, orphan source, donor deletion, legacy/future/corrupt data and the existing example phrase. Four publication comparisons failed and one collected copy was refused. The legacy witness was not attempted on this revision. Receipt `9537cf38b2a46bb5a6b4375bafd99fd2990290a92dc5b481362e6901db382e84`.
- `3232ee2f5`: normalized nested recipe fields through the same JSON value representation used by passthrough reconstruction. 54/55 Studio cases passed, including legacy/future data, removed donor, rejected bytes and verified sibling repair. The final test attempted to slow the full-length fixed audio beyond the available recording; the existing tempo guard correctly refused this request. Receipt `17e6506859b9dae05780e227b727a737e60542f22db7707bee4c021b52c89ad6`.
- `d436e925b`: a recipe-only dependency can be offline during ordinary Open. A repair requires all selected replacements to remain available on verified decode. Exercise removal after Locate, followed by restoration and a fresh publication attempt.
- [Review revision `1f3381e9e`](https://github.com/mojomast/rizzdaw/compare/3e3f2dee5...1f3381e9e): verify refusal preserves the same document, then increase tempo legally before recalling the historical phrase. The v1 source and compatibility checks are isolated from the consolidated candidate.

Legacy audio has no recipe to restore. Unknown versions and invalid payloads should survive resaving as opaque metadata with ordinary WAV playback. Missing or replaced recipe-only source audio must prevent recall while leaving the print playable. An offline source still used by an arrangement clip retains the existing project admission rules. Restoring original bytes at the expected location and explicitly relinking to a different location are distinct recovery cases.

Cross-reader check: move a collected project, quarantine original generated files, run a [pre-schema controller](https://github.com/mojomast/rizzdaw/commit/75152e38e) in another process to mute a track and save a sibling, compare opaque clip fields and audio, then reopen under the new reader. Verify edited controls, crop bounds, exact all-channel PCM, independent take identity and one undo/redo. This exercises one preceding reader version; compatibility with earlier releases requires separate evidence.
