# Studio recovery beyond the UI component inventory

## Follow-up: historical engineering outside the editor

[UI01 U13–22](https://github.com/mojomast/rizzdaw/issues/107#issuecomment-8005528659) follows the original twelve rows. The historical file counts include 87 engine examples, 24 engine tests, 99 Forge visual examples and 14 DSP examples. The following are source findings, not current executable evidence.

|Evidence|Recovery decision|
|---|---|
|`4f05acd54` T-164 `crates/rizz-persist/src/backing.rs`|Astra: compare historical WAV provenance against current loading and freeze probes. Test unchanged media, a changed patch or tempo, a missing key and two independently edited clips sharing one WAV. Preserve audio on uncertainty. The draft key format is not approved; a load warning alone cannot create a verified print.|
|`f8674c656`, `89a57d932` track MIDI effects and K5 linked reprint|U21: compare transformed events at playback and print. U01 edits pattern pitches only. Review engine/format requirements separately.|
|`57e868701` paired Matrix depths; historic Forge VM and shared UI|U22: compare grouped inspection against current Matrix and U06 before adding controls.|
|`04388b101`, `2c560c785` renderer laboratory|Prefer deterministic reference audio, compensation and graph-continuity probes for RE2. Rerun against current renderer before crediting results.|
|`38a450e3d`, `ac63953cd`, `a370f8826` experimental Manifold|Compare shared-source memory and routing probes with current Grains. Separate upstream pins and historical Windows harnesses cannot qualify S1.|
|`b26ac1521`, `e1b2fdcf7`, `5b3bc1380` Forge VST3|Historical standalone adapter/editor; keep distinct from embedded Forge and existing plugin ownership.|
|`fa1850dea`, `0fa3bcd9c` Forge visual model|Inspect envelope geometry and inverse-gesture tests for reuse; examples do not imply a missing production editor.|

Static review at `1a37b172c`. Ten Luna investigations plus coordinator checks across all local Git refs. The non-shallow checkout had 7,308 reachable commits, 1,472 refs and 3,203 tracked paths. `git log --all --format= --name-only --no-renames` identified 633 absent historical paths ending in `.rs`, `.py`, `.js`, `.ts`, `.sh`, `.ps1` or `.toml`. This includes harnesses, renames, experiments and generated files. The inventory covers reachable history; targeted source review cannot establish runtime parity or detect every lost behavior inside retained files.

|Workflow|Where it exists|Current Rune gap and decisive acceptance test|
|---|---|---|
|Insert/delete time or duplicate a whole section|`352bcc925` Classic `session/arrange/time.rs`; deferred T-223|Move clips, automation, sections, cues and loop together. Test boundary-spanning clips, undo as one edit, reopen and compare every anchor.|
|Recording delay calibration|Current Classic `apps/rizzdaw/src/capture/timing.rs:163,259`, CLI `apps/rizzdaw-cli/src/alignment.rs`|No corresponding measure-and-apply route located in Rune. Use two generated WAVs with known lag and polarity, require explicit correction, and preserve existing takes.|
|Compare alternate MIDI takes|`9af59bff681d` Classic `midi/variations.rs`|Compare three options, audition without changing source, refuse stale or identical choices, apply one undoable change. Drum variation and take comping are different workflows.|
|Scale-locked folded Piano Roll|`8fdb0d12f7ad` Classic `midi/roll/scale.rs`|Rune has scale selection and degree labels. Check pitch restrictions and folded draw/hit agreement after zoom and scrolling.|
|Diatonic progression entry|`4127123a1fa5`, `90bfdf7e79a` Classic `midi/chords.rs`|Rune already has chord stamps, inversion and strum (`studio/notes.rs:660,2120`, `controller/notes.rs:370`). Check multi-chord progression placement and chord lane separately.|
|Eight project-bound intent recipes|`76ab60d00` CLI `agent/intent.rs`|Historical planning workflow. Require stale revision and read-only refusal before considering a port. No automatic application implied.|

The [earlier branch ledger](wsp2-remote-audit.tsv) explicitly deferred T-223, K2, K3, K9 and CLI intents. Review behaviors individually rather than merging their cumulative branches. Stretch/pitch already has Rune controller and Studio paths; Mixer precision entry has a live host. Backup recovery sequencing warrants execution before declaring it missing. The old Forge filter seam returning zero is unsuitable as a replacement. See the [UI audit](s1-ui-wiring.md) for the separate nine view candidates.
