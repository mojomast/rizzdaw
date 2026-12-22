# Kyle's Windows Studio session

**Play now:** use the tested command on the private card on the laptop. It opens the collected Tidemarks working copy in `d39538b44`. Press **Space**. The [Windows operator verified](https://github.com/mojomast/rizzdaw/pull/8#issuecomment-7970075720) the command, playback indicators, independent media, note history and cold reopen. A blank Forge project is ready too. Paths and listening notes stay on the laptop. If muted, output is unavailable or volume is unsuitable, stop and ask Kyle. No microphone, physical MIDI or external effects needed for this session.

**First-play build:** `d39538b44`; record the actual hash from the local card. Use live MIDI note velocity and track volume. Apply drafts and commit any pending takes before saving or exporting. Microphone checks require confirmed local-only storage and a deliberate operator start. A captured WAV is not yet a committed take.

**Play your own part:** stop, open **View → Tracks → + Forge instrument**, then hold **A** on the full Notes page. Save your edits to the working project.

## 15 minutes · make something and hear it again

1. **0–2 min — first impression.** Launch the verified `studio.exe` from the local card. Notice what opens, what you can find and time to first sound. If Welcome appears, choose **Enter Studio**. Use **Ctrl+O** to open the prepared Tidemarks working copy. Press **Space** to play, then stop. Is the opening clear and dynamic? If meters move but you hear nothing, report that separately.
2. **2–6 min — play.** **Ctrl+N** → new project in the working folder. **View → Tracks → + Forge instrument**. On the full **Notes** page (**Ctrl+5**), leave text fields, hold **A**, release and try **D** and **G**. Does the initial attack feel different from later ones? Typing auditions; it doesn't write the phrase.
3. **6–9 min — write.** Click three empty cells in the first bar. Drag one note, then Shift-drag to resize. Listen, **Ctrl+Z** to undo, **Ctrl+Y** to redo. Stop. Which action felt least obvious?
4. **9–12 min — keep it.** **Ctrl+S**, use a fresh name if asked and check the saved status. Quit, then open the saved project with the same executable. Check the phrase and patch. Keep generated media beside the project.
5. **12–15 min — deliver.** **Ctrl+8 → Full song → 24-bit PCM → Mix + stems**. Choose a writable parent. Wait for **Rendered in …**, verify the new folder and check warnings. **Show last export** can still point at an older delivery. Listen to `Master.wav` and the Forge stem. A MIDI export does not render audio.

## Longer session · about 45–60 minutes

- **10 min — edit the generated piece.** Open the Tidemarks working copy. Compare the quieter break with the return. Find **Drift → Channels at bar 5** (Sounding plays first). Change **Selected velocity**, not **New vel**. Listen from just before the entry, undo, listen, redo. Reselect after history changes. Save under a new name, quit, reopen and export again. The operator checks the original digest, baseline vs undo and redo vs reopened WAVs over the same range.
- **10 min — arrange and mix.** Loop a phrase, change a chord or phrase, move a clip and undo. Compare grouped gain/pan, a send and its return. Edit an automation point and listen across it after a seek. Try the Mixer floated and rejoined. Note focus, readable values, access by keyboard and any lost context.
- **10 min — audition sounds.** Compare a Forge preset with an edited draft. In the prepared Strings project compare Pluck and Bow, change one note, **Print to track**, listen, then **Restore notes** on the intact print. Reprint before export. In the Grains project select the short audio clip → Compose → **Grain preview → Selected clip → Prepare keys**. Press C4 and hold through automatic release, retrigger, try **Stop keys**, prepare again and print a short phrase. Compare meters, cue and print. See the [entry sheet](rw26-native-entry.md) for exact controls.
- **10–15 min — music.** Listen to Northbound Static's transition, Low Lantern's reprise vs Control, then the low-end and pad-keys duets. Which part would you keep, mute, play over or rewrite? The electric bass precedes the sub. Pad-keys and single-hand share three pluck unisons per phrase with the reference schedule; judge them by ear. The compressed Lucas workload is a timing reference, not a 108 BPM recording.
- **5–15 min — confidence.** Reopen a collected copy from a separate working location. Review the prepared recovery example with the operator; keep the original intact. Listen to the final mix and individual stems. Source stems omit returns and master processing. Log where you hesitated, any missing audio, and whether you'd keep working here tomorrow.

**Listening notes:** first sound, perceived delay, dynamics, clicks, balance, enjoyment, and confidence after reopen. **Technical notes:** timestamps, actual device, sample rate, frame counts, levels, file identities, UI state and repeatability. A render comparison cannot supply a listening judgment.

## Integrator's local card

Windows keyboard check: verify **Ctrl+S** outside text entry, with **File → Save** as fallback. Rune `be41145` `crates/rune/src/input/key_table.rs:149–179` sets the primary shortcut flag from native Ctrl. Script `ctrl: true` alone does not do that; use `cmd: true` for scripted primary shortcuts. Studio `src/bin/studio.rs:1453–1476` accepts primary+5 or Alt+1 for Notes; Alt+5 opens Routing. Verify the physical shortcuts before putting them on the card.

Put the tested one-line launch command first. Use the absolute Studio executable and the absolute path to the editable copy, each individually quoted. For Tidemarks use **Ctrl+K → Collect project and media…** into a separate working parent. **Collect leaves the reference open.** Close it and launch the collected `.rizz` from a fresh PowerShell window. Verify the working path, sound and an edit across cold reopen. Leave a fresh, launch-tested copy for Kyle. Confirm the original digest is unchanged and a separate blank Forge project saves and reopens. Complete this first-play check before waiting for the rest of the library.

Fill in and verify locally: Studio path / SHA-256 / bytes, CLI and delivery paths / hashes, working directory, approved default output, blank-project folder, working copies, native demos, export parent and any blockers. Use Cargo's actual `compiler-artifact.executable` with `profile.test=false` on the labeled full SHA. `--version` alone does not identify this build. In a clean process ensure no `RIZZ_AUDIO=0`, `RIZZ_AUTOPLAY` (even `0`) or `RIZZ_PROJECT` overrides. Do not reset user preferences. Check startup preferences before no-argument launch; avoid unrelated recent files. Verify the checkout's Night Market assets for Welcome. In PowerShell, with the verified paths assigned, use `& $Studio` or `& $Studio $WorkingProject` (one positional path bypasses Welcome). Close the prior process before cold reopen.

From the verified full checkout use existing Python 3.10+ only, a new private parent `$Music` on a hard-link capable volume, and the same-pin `$Cli`. Each child must be absent. Check the source guards and exit status at each step; preserve partial runs and stop on failure. Omit Linux `--sparse` on Windows.

```powershell
$env:RIZZDAW_CLI = $Cli
python -B examples/agent-tidemarks/run.py "$Music\Tide" --render
if ($LASTEXITCODE) { throw 'Tidemarks failed' }
python -B examples/agent-northbound/run.py "$Music\North" --render
if ($LASTEXITCODE) { throw 'Northbound failed' }
python -B examples/agent-ensemble/run.py "$Music\Lantern" --render
if ($LASTEXITCODE) { throw 'Low Lantern failed' }
python -B examples/forge-performance/replay.py $Cli "$Music\Forge"
if ($LASTEXITCODE) { throw 'Forge replay failed' }
```

Open and verify `Tide\Tidemarks.rizz`, `North\Northbound Static.rizz`, `Lantern\Low Lantern.rizz`, `Lantern\Control.rizz` and `Forge\fw289-{low-end,pad-keys}-duet.rizz` (two files). Preserve originals and backing folders. Collect the editable demos separately; Save As alone may share backing media. Create the native demos in Studio: a few editable Plucked String notes and a short locally rendered, audible C4 audio clip for Grains. Verify print, reopen and export before marking them ready. Record actual paths locally only. Keep the [native two-delivery comparison](../../examples/agent-tidemarks/delivery.md) separate from this musician exercise.
