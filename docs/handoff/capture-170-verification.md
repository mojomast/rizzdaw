# RE-CAPTURE-170 — mixed pedal channels through monitored capture, commit, save, reopen

Pin `51549a773dc5c5e4a73e20fa0bdb8c9f44dd6d6b`. Actual scratch test driving the
real injection path plus controller commit (branch untouched). **PASS.**

- Mixed channels: ch0 note with pedal down, ch1 note without pedal; both
  released while pedal held, pedal lifted later.
- Captured gates exact: ch0 key 60 duration **768 ticks** (release deferred to
  pedal lift), ch1 key 64 duration **230 ticks** (immediate release) —
  per-channel pedal semantics preserved through monitored capture
  (`take_monitor_events` consumed without loss).
- Commit through real `record_midi` accepted; save_copy + reopen: both gates
  present with bitwise-exact durations; the reopened ch0 gate is editable
  (`resize_note` accepted).
