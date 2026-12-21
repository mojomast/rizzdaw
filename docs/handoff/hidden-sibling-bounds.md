# RE-BOUNDS-84 — hidden sibling vs explicit bounds

Queue item RE-BOUNDS-84. Result: **PASS 6/6** —
`docs/handoff/check_hidden_sibling_bounds.py`; evidence in
`docs/evidence/hidden-sibling-bounds.json`.

Findings: explicit loop bounds always win over hidden longer content;
hidden siblings flagged and preserved (never silently played, never
destructively trimmed); automation beyond the loop hidden identically;
widening the loop reveals hidden content without any content edit.
