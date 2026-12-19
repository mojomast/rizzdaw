# Forge · make a held note move

Start with a saved, editable project. Put a
long synth note on a dedicated track in MIDI Studio. Leave space after it
so you can hear the release. Save again before opening Forge.

## Try a triplet pulse

1. In **Files**, search `type:forge bank:wobble`. Click **Wobble 1/8T**
   or focus it and press **Space**. This auditions the preset at project
   tempo. It doesn't play your score.
2. Select the synth track and press **Enter** on the preset, or drop it on
   the track lane. This opens a local draft. To start from the track instead,
   choose **Project → Forge instrument…**. Under **Choose an instrument track**,
   choose **Convert synth** for editable synth clips or **Edit Forge** for an
   enabled Forge instrument. A name in the list doesn't guarantee eligibility.
3. On **Simple**, use **Find preset** and **Select match** if you still need
   to choose the sound. Choosing a preset replaces the draft, including its
   routes. The waveform is a visual aid. Use **Apply** to regenerate the
   backing, then play the arrangement. Count three pulses per quarter note.
4. Reopen the track. Lower **Wobble Depth**, apply and compare the same note.
   Use **Cancel** to discard a draft or **Undo** for a completed edit. Save
   the project to keep the result.

## Change one thing at a time

On mapped presets, **PERFORMANCE** provides four shortcuts. These differ
from **Macro 1** and the other sources under **MACROS / MATRIX SOURCES**.

| Control | What changes |
| --- | --- |
| **Wobble Rate** | LFO 1's division. A fixed choice **clears the rate pattern**. |
| **Wobble Depth** | Matrix slot 1 depth. Check its destination on **Mod**. |
| **Grit** | Filter 1 drive and a linked enabled Shaper. Use **Unlink Grit from Shaper** to leave inserts alone. |
| **Vowel/Table** | Oscillator 1 position in its wavetable. |

On **Oscillators**, pick a **Wavetable**, then move **Position**. Listen for
a change in the overtones before adding **Warp** or **Unison**. On **Filter**,
lower **Cutoff** until the bright edge just disappears. Raise **Resonance**
slightly to hear where the sweep turns. Use [Mod](modulation.md) to change
the rhythm. Add [bass effects](sound-bass.md) after checking the dry sound.

## Try Prism Relay

Start with a fresh four-bar song. [Prism Relay](../examples/forge/prism-relay.recipe.json)
gives the Lead a three-voice sync sound over a quieter mirrored wave. One
triangle LFO moves their table positions in opposite directions. Stronger
notes open the filter. Start in a writable copy of the extracted folder or
the repository root, where `examples/` is visible. Choose a fresh folder
name if `Prism` already exists. In PowerShell, replace `rizzdaw-cli` with
`.\rizzdaw-cli.exe` to use the bundled CLI.

```sh
rizzdaw-cli new-song Prism --bars 4 --bpm 120
rizzdaw-cli plan Prism/Song.rizz examples/forge/prism-relay.recipe.json
rizzdaw-cli apply Prism/Song.rizz examples/forge/prism-relay.recipe.json Prism/Lead.rizz
rizzdaw-cli render Prism/Lead.rizz Prism/Prism.wav --range 4 --pcm24
```

Open `Prism/Lead.rizz` with **Project → Open trusted Forge project…**.
Choose **Project → Forge instrument… → Edit Forge** for Lead. On **Oscillators**,
try `sync-aa` against `sync` at Warp 0.25 or `mirror-aa` against `mirror` at
0.75. For a clearer comparison, solo the lead, turn down the other oscillator
and play a high held note. Listen for stray tones moving against the melody
as you change pitch. The AA choices soften the resets. At extreme pitches
they gradually return to the original wavetable to keep the note pitched.
Use the original choices for a harder edge or to match an older sound.

Existing patches keep their modes. An older build may only play the
compatibility print for an AA patch. Keep the generated WAVs with the song.
See [warp quality and measurements](forge-warp-quality.md) for the tradeoffs.

## Reopen a song

Keep the backing media beside the project. Ordinary playback can use the
printed audio. For a song you trust, **Project → Open trusted Forge project…**
checks the score and backing for live editing. If you see **Compatibility
audio**, don't trim or move the print to change the notes. Restore the matching
song and media first. Unfreeze a frozen track before editing.

Resolve local changes before switching songs. If the project changes under
the editor, copy the settings you need before discarding the retained draft.
See the [Forge design](forge-design.md), [playback notes](forge-playback.md)
and [agent exercise](agent-guide.md#make-it-wobble).
