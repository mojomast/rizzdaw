# RE-ROLL-53 — piano-roll interchange boundaries

Queue item RE-ROLL-53 (input O+N, destination QA). Result: **PASS 11/11**
— `docs/handoff/check_piano_roll_interchange.py`; actual importable MIDI at
`docs/evidence/piano-roll-fixture.mid` (SMF type-0, division 960).

Findings:

- exact-adjacent same-key notes share one lane (off==on reuse);
  overlapping notes take separate lanes
- split at an interior tick produces halves sharing the exact split tick
  with zero tick loss at outer edges; halves reuse one lane — splitting is
  lane-neutral
- split at exact on/off endpoints rejected (degenerate zero-length half)
- merge of exact-adjacent halves restores the original losslessly;
  mismatched keys and gapped notes rejected — exact adjacency required
- byte-level verification: the exported MIDI streams note-off before
  note-on at the shared boundary tick
