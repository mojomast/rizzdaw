# RE-MULTI-77 — group note edits

Queue item RE-MULTI-77. Result: **PASS 8/8** —
`docs/handoff/check_group_note_edits.py`; evidence in
`docs/evidence/group-note-edits.json`.

Findings: transpose uniform with intervals preserved and timing untouched;
shift preserves durations and inter-note spacing exactly; velocity scaling
clamps at 1..127 never wrapping; deselected notes never modified.
