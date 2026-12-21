# RE-PRESET-112 + RE-COST-113 — actual-consumer verification

Queue items at pin `0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f`, scratch
tests in the real forge controller (branch untouched). Result: **BOTH
PASS.**

**RE-PRESET-112** — replace and undo integrity: preset A applied, replaced
by preset B (patches actually differ), single undo restores A byte-exact,
redo restores B byte-exact — one undo entry per application.

**RE-COST-113** — multi-instance independence: three forge instances on
separate tracks with distinct presets; editing the first instance's scalar
never touches instances 2/3; distinct presets stay distinct; all three
exact through save/reopen. Scope note: this verifies independence and
correctness of multi-instance state; raw memory-delta measurement is not
part of this check.
