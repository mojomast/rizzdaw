# Opening a project with Forge instruments

Use ordinary **Open** for a project you received from someone else or when
you just want to hear the saved mix. Each Forge part plays its printed audio.
Keep the backing files with the project. Missing media can leave a part silent.

## Play a trusted local instrument live

1. Save the current project and finish any pending edits or dialogs.
2. In the project menu choose **Open trusted Forge project…**. Select a local
   `.rizz` or JSON project whose source and referenced files you trust.
3. Leave the current project unchanged while verification runs. Opening a
   modal or editing can cancel the request. If cancelled, let the previous
   check finish before trying again.

The check compares the saved instrument, score and backing audio. It cannot
establish who authored the files. A successful open plays each enabled,
verified instrument instead of mixing it with its print. Disabled parts use
the print. If verification fails, the current session stays open. Restore
the matching files or use ordinary **Open** to hear the available prints.

Trust applies to this open only. Recents, startup, recovery and ordinary
agent edits do not enable live Forge. Choose the trusted command again
after reopening if you want live playback.

## Editing and saving

After opening a trusted song, choose **Project → Forge instrument…** and
select **Edit Forge** on the enabled track. [Edit the patch](forge.md),
choose **Apply** to regenerate its backing audio, then save the project.
If the track is frozen, thaw it first. If it says **Compatibility audio**,
check that you opened the matching project and backing files using the
trusted command.

The backing clip represents the whole part. Trimming it does not change
the embedded notes or patch. Keep the matching WAV even for live playback:
a changed or missing backing can prevent verified playback or saving.

## Sharing with someone using 0.9.0

Copy the whole song folder before exchanging edits. In a compatible song,
0.9.0 can play the printed part and save a mix change such as lowering the
Lead fader. It cannot edit the Forge sound. Ask the recipient to keep the
print intact and save under a new name alongside the original. When the
folder comes back, open the returned copy and check the mix before editing
the instrument again.

The print covers the instrument only. **Routing version 2 requires a newer
build than 0.9.0.** A built-in effect that 0.9.0 does not recognize can
also prevent opening the project. For those songs, use the same build to
exchange edits or send a rendered WAV for listening.
