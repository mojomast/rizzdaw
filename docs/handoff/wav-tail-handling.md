# RE-TAIL-65 — WAV tail handling (fallback)

Queue item RE-TAIL-65 (FALLBACK, input O+A, destination Linux). Result:
**PASS 6/6** — `docs/handoff/check_wav_tail_handling.py`; evidence in
`docs/evidence/wav-tail-handling.json`.

Findings:

- odd-sized ancillary chunk (7-byte LIST) parses with correct word-align
  padding; trailing digital silence is included in the final frame count
  and verified as exact 0.0f; leading content intact
- truncated data detected: file ending mid-data-chunk rejected with a
  named error; byte counts not a multiple of the block size rejected
