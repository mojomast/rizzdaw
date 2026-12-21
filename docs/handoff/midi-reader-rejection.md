# RE-CRC-56 — MIDI reader rejection controls (fallback)

Queue item RE-CRC-56 (FALLBACK, input O+A, destination Linux). Result:
**PASS 8/8** — `docs/handoff/check_midi_reader_rejection.py`; evidence in
`docs/evidence/midi-reader-rejection.json`.

Strict-reader controls:

- valid running-status file parses — compressed events decode to exact
  key/velocity pairs (positive control proving rejections are selective)
- truncated chunk (mid-track cut) and truncated header rejected with
  named errors
- overlong VLQ delta (5 bytes) rejected
- orphaned running status (no prior status byte) rejected
- type-1 file with tempo events in two tracks rejected as inconsistent;
  tempo in track 0 only accepted
