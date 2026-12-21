# RE-ORDER-68 — cross-channel overlap ordering

Queue item RE-ORDER-68 (input O+N, destination Linux). Result:
**PASS 5/5** — `docs/handoff/check_cross_channel_overlap.py`; evidence in
`docs/evidence/cross-channel-overlap.json`.

Findings:

- overlapping same-key notes pair per (channel,key) — cross-channel
  overlap never mispairs; durations exact
- same-channel overlapping same-key pairs FIFO: first-on pairs first-off
- export ordering deterministic: byte-identical regardless of input
  order (canonical sort); at equal times offs precede ons in the stream
