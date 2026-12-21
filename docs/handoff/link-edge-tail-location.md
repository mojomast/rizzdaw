# RE-LINK-94 + RE-EDGE-97 + RE-TAIL-95 + RE-LOCATION-96 — actual-controller verification

Queue items at cumulative `e1c172843cf9f1de3d60c276acb5e88dcb917cf3`
(scratch worktree tests, branch untouched). Result: **ALL PASS in the real
controller.**

**RE-LINK-94** — locked: add/paste/transform reject with the exact source
bitwise untouched (Arc identity), serialized sibling exact through
save-copy; unlock and the retried edit succeeds. Frozen: same rejection
exactness — project bitwise untouched through rejections; thaw and retry
succeeds. Note: `set_track_locked` is itself undoable (verified en
passant). Linked-clip scope: arrange-level linked rejection is covered by
the branch's own tests at this pin; note-level link semantics are a
documented gap in this check — see handoff receipt.

**RE-EDGE-97** — simultaneous release/new attack at the same tick under
grouped transposition: release of the moved note lands exactly on the
stationary note's attack tick; event stream intact (4 events, none lost
or doubled at the shared tick); undo restores the original event stream
bitwise and the original snapshot by Arc identity.

**RE-TAIL-95** — chord ending exactly at the clip's last tick plus
overlapping earlier releases and a rest, through real export/reimport
into a fresh project: exact tuple multiset preserved, all three chord
notes end at the final tick, both overlapping notes release together,
the rest stays empty. **Format-semantics finding (not a defect):** the
MIDI round trip serializes in canonical time order — insertion order is
not preserved across export/reimport, values are.

**RE-LOCATION-96** — moved project with the origin deleted (obsolete
absolute shadow): reopen exact, notes intact, media bytes identical.
Missing media after deletion produces named-error or visibly-absent
behavior — never silent substitution.
