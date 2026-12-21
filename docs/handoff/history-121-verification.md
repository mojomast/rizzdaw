# RE-HISTORY-121 — stop and undo after dirty multi-bar save

Queue item RE-HISTORY-121, actual-controller verification at
`87df5f011250b21c16c36fa1ddc6188a118bc382` (task/rune-live-integration,
scratch test never committed). Result: **PASS.**

16-bar keys import, note removed deep in the arrangement (dirty multi-bar
edit), save while dirty: persisted bytes carry the edit. After transport
stop, undo is still available and restores the removed note — the restored
grid is the exact multiset of the original; save neither consumes nor
reorders undo history. Redo re-applies the removal exactly.
