# RE-CAP-89 + RE-LANES-90 + RE-MOVE-93 — actual-controller verification

Queue items at exact `ac62804e054022e12840a991de84394ce5791663`, scratch
worktree tests only (branch untouched) — `controller::notes::re_checks`.
Result: **ALL PASS 3/3 in the real controller.**

**RE-CAP-89** — 16-bar clip seeded through the real importer, filled to
exactly 4096 notes with a non-overloaded schedule (one attack per 14
ticks, duration 8, keys cycling). The 4097th `add_note` is rejected with
the original snapshot bitwise untouched (Arc identity) and no history
disturbance; a rejected edit in a redo-armed state leaves redo armed and
functional.

**RE-LANES-90** — multi-channel same-key import (ch0 key60 vel90 [0,480],
ch1 key60 vel50 [0,720], ch0 vel70 [960,240]) through the real midly
importer: FIFO pairing per (channel,key) exact — durations and velocities
pair correctly across channels. Note-only export then reload preserves
exact tuples and order.

**RE-MOVE-93** — rolled chord in the actual controller: clipboard order
preserved exactly (not time-sorted), group transform moves chord tones
in order leaving unselected notes untouched, save-copy reopen preserves
the moved chord exactly, and the exact inverse transform restores the
original rolled chord bitwise.

No defects found — nothing to escalate to Linux.
