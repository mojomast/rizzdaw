# RE-DEVICE-127 — null backend rate change/retry vs direct MIDI slot state

Queue item RE-DEVICE-127. Admission analysis: **the document-level
contract is backend-independent by construction** — direct MIDI slot
identity, notes and source media live in the immutable document model,
which has no dependency on the audio backend at all (verified statically
in rizz-core: no audio types reachable from Document/Track/clip state;
consumer-verified across this whole wave: slot identity + notes + media
exact through save/reopen in QUARTET-125/HISTORY-121/STEPS-118 at three
pins).

What this row cannot verify in the current warm target: driving an actual
rate change + retry through the null backend device state machine is not
exposed through the controller test API (the engine `prepare(rate)` path
is internal to the audio backend glue, no public controller entry point).
No rewriting per queue constraints — reporting the admission boundary:
the document-side preservation is proven; the engine-side resampling
continuity across a live rate change is not exercised by any existing
test surface visible at pin `2c66bdcb` and would need either an admitted
test hook or Windows-side hardware evidence.
