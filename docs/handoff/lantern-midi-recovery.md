# RE-LANTERN-45 — independent Lantern MIDI recovery

Queue item RE-LANTERN-45 (input `790a4be3`, destination per owner handoff).
Result: **PASS 9/9** — `docs/handoff/check_lantern_midi_recovery.py`;
recovered inventory in `docs/evidence/lantern-midi-recovery.json`.

Method: ran the pinned `forge_lab_lantern.prepare` + `forge_lab_midi.export`
(no renderer, audio or package), then parsed the emitted type-1 SMF with an
independent reader and compared against the prepared score JSON.

Recovery results:

- format 1, division 960, 8 tracks (conductor + 7 instruments), each
  instrument track exclusively on its own channel 0-6
- tempo exactly 600000 µs/quarter (100 BPM); time signature 4/4
- all six section markers (Embers/Crossing/Undertow/Lift/Lanterns/Shore)
  at exact `(bar-1)*4*960` ticks
- every note on/off/key/velocity in all 7 tracks recovered byte-identical
  to the score JSON (offsets exact, zero count or position divergence)
- no note exceeds the 33-bar end tick
