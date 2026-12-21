# RE-BEAT-114 — 32-step stdin beat contract

Queue fallback RE-BEAT-114 at pin `0b91a25b01ec93a4d83dce4cce0e9ddd8d27798f`
(real `rizzdaw-cli beat -` consumer). Result: **PASS 6/6** —
`docs/handoff/check_beat_stdin_contract.py`.

- 32-step v2 rack on stdin accepted; echo preserves original wire values
  byte-exact (steps+extra arrays)
- duration contract exact: 32 steps at 120 BPM = 4.0 s = 192000 frames at 48 kHz
- stereo RIFF/WAVE output, non-silent rendered audio
- contract floor enforced: 3-pad rack rejected with the documented 4–16
  message; output never clobbers an existing file (observed en passant)
