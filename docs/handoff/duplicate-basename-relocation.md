# RE-LINK-61 — duplicate basename relocation

Queue item RE-LINK-61 (input O+N, destination QA). Result: **PASS 8/8** —
`docs/handoff/check_duplicate_basename_relocation.py`; evidence in
`docs/evidence/duplicate-basename-relocation.json`.

Findings:

- same-basename files in two relative directories resolve correctly by
  hash; relocation preserves both resolutions byte-identically
- swapped files are REFUSED with a diagnosis naming where the content
  actually is — never silently accepted (no hash bypass)
- corruption is diagnosed distinctly from swapping
