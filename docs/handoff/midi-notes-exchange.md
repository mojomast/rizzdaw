# RE-NOTES-44 — Low Tide MIDI round trip

Queue item RE-NOTES-44 (input O+Q, destination Linux). Result: **PASS 8/8**
— `docs/handoff/check_midi_notes_exchange.py`; unsupported lane inventory
in `docs/evidence/midi-notes-exchange.json`.

Findings:

- Low Tide notes at 960 PPQ convert to SMF losslessly (division 960 exact
  in header); every event round-trips with identical absolute tick, kind,
  key and 7-bit velocity through a running-status stream
- equal-tick note-off-before-note-on ordering survives the round trip
- running status compression verified active

Unsupported lanes identified (4): voice-lane-identity (SMF channels are
timbral, not allocation lanes), polyphonic-aftertouch (in-spec but
discarded by both hosts per RE-PRESS-31), per-note-pitch-bend
(channel-scoped), non-integer velocity (7-bit only).
