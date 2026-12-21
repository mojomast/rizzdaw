# RE-UNISON-58 — unison SMF export capacity

Queue item RE-UNISON-58 (input O+N, destination QA). Result: **PASS 7/7**
— `docs/handoff/check_unison_smf_export.py`; evidence in
`docs/evidence/unison-smf-export.json`.

Findings:

- 15 simultaneous same-key unisons export across exactly 15 distinct
  channels; channel index 9 (GM channel 10) is excluded
- durations survive independent reparse exactly, including nested unisons
  with staggered end times
- 16 simultaneous unisons overflow: the error is raised BEFORE any bytes
  are written — no partial file exists
