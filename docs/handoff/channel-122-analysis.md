# RE-CHANNEL-122 (fallback) — multi-channel export/reimport field recovery

Mirror-level analysis over the MIDI semantics already consumer-verified in
RE-ROLL-53/RE-PICKUP-59/RE-TAIL-95. 4/4 checks.

Channel identity 0–15 survives export/reimport exactly (part of the wire
tuple). Irrecoverable on reimport: note-off velocity (canonical writer
emits fixed/zero-velocity offs), per-note polyphonic aftertouch (not part
of the note tuple), and any channel-level pitch-bend/automation nuance
interleaved with notes — these are format-semantics losses, not
implementation defects. Same-pitch overlap on one channel depends on the
byte-level off-before-on adjacency verified in RE-ROLL-53.

Scope honesty: mirror analysis; no new consumer execution this row.
