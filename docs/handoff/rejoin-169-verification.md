# RE-REJOIN-169 — same-named MIDI replacement, stale writer, new take owner

Pin `51549a773dc5c5e4a73e20fa0bdb8c9f44dd6d6b`. Actual scratch test driving the
real driver-callback injection path in `midi_input` (branch untouched). **PASS.**

1. Held gate + pedal down mid-take, same-named device replacement:
   in-flight take fails verbatim **"MIDI input replaced"** — never half-committed.
2. **No inherited gates**: activity is (0, false) immediately after replacement —
   no held notes or pedal state carry over.
3. **Stale writer inert**: packets written through the pre-replacement writer
   open no gates and are never captured.
4. **New take ownership**: a fresh take captures exactly the replacement device's
   notes (1 note, correct key) — zero phantom notes from the stale writer.
5. **No automatic commit**: capture materializes only through manual
   `stop_take`; replacement itself never completes or commits anything.
