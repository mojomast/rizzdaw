# RE-TAIL-37 — natural note-off and tail bounds

Queue item RE-TAIL-37 (input O+Q, destination QA). Result: **PASS 10/10** —
`docs/handoff/check_tail_bounds.py`; computed tables in
`docs/evidence/tail-bounds.json`.

Low Tide facts: 100 BPM, 960 PPQ, end tick 28800; final chord (index 5,
length 15 sixteenths) rings naturally — the natural-off case.

Computed bounds:

- env1 release per patch denormalized via canonical `0.001*20000^x` log
  expansion; all inside 1ms..20s
- note-off frames scale exactly inversely with tempo (60bpm exactly 2x
  120bpm); release tail frames are TEMPO-INVARIANT because the envelope is
  seconds-based — natural end minus note-off is constant per patch at
  every tempo (verified 60/100/120/180)
- three distinct quantities separated: envelope end == voice retirement
  (canonical retirement coincides with release completion); actual nonzero
  PCM extent is bounded above by envelope end + the bounded smoother
  window (5ms)
