# RE-PRESS-31 — pressure/velocity/aftertouch capability matrix

Queue item RE-PRESS-31 (input O+G, destination QA). Result: **PASS 12/12** —
`docs/handoff/check_pressure_capability.py`; exact MIDI pressure phrase and
capability matrix in `docs/evidence/pressure-capability.json`.

Capability matrix (source-pinned):

| Event type | Studio | Plugin |
|---|---|---|
| velocity | supported per-note | supported per-note |
| channel pressure | supported as sample-accurate pressure performance input | supported as normalized 0..1 mod source + host input |
| sustain CC64 | supported (pedal lane) | supported (host control) |
| polyphonic aftertouch | **UNSUPPORTED — discarded** | **UNSUPPORTED — discarded** |

Exact phrase: 10 events at 960 PPQ — one note (velocity 100), five-step
channel-pressure ramp 0→32→96→127→0, one poly-aftertouch event at tick 480,
sustain pedal down/up. Survival analysis: all events capability-mapped in
both hosts EXCEPT the single poly-aftertouch event, the only discard.
