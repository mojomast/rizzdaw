# RE-ROLLSNAP-105 + RE-SNAPFILE-101 + RE-SAVELOOP-102 + RE-CANCEL-103

Queue items at cumulative `e1c172843cf9f1de3d60c276acb5e88dcb917cf3` /
correction `a316986977719281db8b148be327d3d8be164971` (scratch tests,
branch untouched). Result: **ALL PASS in the real controller/harness.**

**RE-ROLLSNAP-105** — actual Paper Kites keys import; bar-9 roll selected:
50% snap lands exactly at offsets 0/16/35/56, 100% at 0/0/0/0; velocities
and durations unchanged; every unrelated note bitwise exact; undo twice
restores the original by Arc identity.

**RE-SNAPFILE-101** — half-snapped earliest off-grid pickup; real export
and readback exact as a tuple multiset; the other two off-grid pickups
bitwise untouched; tick positions tempo-independent. (The keys score's
only off-grid attacks are the bar-9 roll pickups — earliest selected.)

**RE-SAVELOOP-102** — shifted off-grid loop (1037,5011): save-copy reopen
preserves endpoints+enabled exactly; disabling and re-saving keeps the
range with enabled=false; original project bytes bit-identical through
both sibling saves.

**RE-CANCEL-103** — real studio harness: Save As staged during dirty
Close, transition replaced by Open, stale chooser response arrives — no
file written, no save target adopted, dirty state unconsumed, the Open
decision survives.
