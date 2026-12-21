# RE-PROJECT-46 — actual stem exporter relocation exercise

Queue item RE-PROJECT-46 (input O+A, destination Linux). Result: **PASS 7/7**
— `docs/handoff/check_stem_export_relocation.py`; evidence in
`docs/evidence/stem-export-relocation.json`. Exercised the ACTUAL
`rizzdaw-cli render` built from source at pin A `790a4be3` (cargo build in a
detached worktree), not a mirror.

Results with synthetic media (new-song fixture, relocated with abs_path
unresolvable):

- relocated project renders through re-resolved relative media
- existing output hard-refused ("Destination already exists"), prior output
  byte-intact
- truncated last frame → hash-gate rejection "content hash differs from the
  project"; no output written
- nonfinite samples: NOT rejected at import — render succeeds but the
  injected region is exactly zeroed in output (sanitized to silence,
  precisely confined: 256/256 in-region samples differ, 0 outside)
- **fixture-design finding**: clips carrying `org.rizzdaw.pattern` render
  their synthesized backing — the backing WAV is hash-validated but NOT
  decoded into audio. Media-content controls are only meaningful on plain
  audio clips (pattern extension stripped): silencing then changes 216952
  output samples.
