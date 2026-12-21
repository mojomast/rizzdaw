# RE-DUET-138 / FREEZE-139 / OVERLAP-140 / RELOCATE-141 — direct-MIDI wave

Queue items at `d2ce06531798b76ad4073acaea8b71b521c854a1`
(task/rune-live-integration), actual-controller scratch tests using the
current constructor (`add_forge_track`/`assign_live_preset`), branch
untouched.

**RE-DUET-138 PASS** — preset reassignment after recording: notes added to
the starter clip survive `assign_live_preset` exactly; reassigned preset
effective; slot + notes exact through save/reopen. (One test-authoring
artifact worth recording: `add_note` invalidates the prior clip snapshot —
reusing it fails `MIDI clip changed · select the note again`, which is the
intended stale-edit protection.)

**RE-FREEZE-139 verbatim boundary** — `freeze_track` on a direct forge
rack track is rejected: **"Bypass the track rack first"**. Freeze/thaw of
a direct-MIDI rack track requires bypassing the rack first; the unbypassed
protection holds. The bypassed path was not exercised (no rack-bypass
entry point found in controller scope within the verification window) —
residual gap stated honestly.

**RE-OVERLAP-140 PASS** — multi-note direct content across the clip
boundary: both notes survive save/reopen; after reopen, one further edit
then a single undo restores the exact reopened boundary state.

**RE-RELOCATE-141 PASS** — project file moved to a different directory
reopens with slot patch exact and starter clips retained.
