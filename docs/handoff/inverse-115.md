# RE-INVERSE-115 — GUI-origin ↔ CLI-direction forge scalar chain

Queue item RE-INVERSE-115 at `0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f`,
scratch test in the real controller (branch untouched). Result: **PASS.**

Verified in the actual consumer chain:

- FORWARD (GUI-origin): `SetPatchValue` edit of filter1.cutoff → effective
  scalar exactly 0.31 in the document; route slots unchanged; print output
  regenerates (new media identity)
- save → reopen: scalar and slots exact
- INVERSE (draft path — the same rizz-vm forge request machinery the CLI
  and agent use): scalar set to 0.77 effective, slots stable, output
  regenerates again
- MATCHED OUTPUT: the same scalar (0.31) reached through either direction
  produces a byte-identical effective `set` map and identical `route`
  array — no directional drift

Original wire values kept throughout (normalized scalars as stored).
Scope: the chain is verified through the real controller + rizz-vm draft
machinery (the CLI's own edit path); the literal rizzdaw-cli binary render
step is not separately re-invoked in this check.
