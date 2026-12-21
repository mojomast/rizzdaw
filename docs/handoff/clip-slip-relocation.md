# RE-SLIP-54 — slipped clip duplication and relocation

Queue item RE-SLIP-54 (input O+N, destination Integrator). Result:
**PASS 9/9** — `docs/handoff/check_clip_slip_relocation.py`; evidence in
`docs/evidence/clip-slip-relocation.json`.

Fixture: stereo clip, nonzero source offset 4800 frames, fade-in 240 /
fade-out 480 ticks, equal_power shape.

Findings:

- duplication preserves source offset and both fades exactly; the media is
  never copied — duplicates share the content hash; position moves while
  length is invariant
- relocation: rehash byte-identical, clip geometry invariant — relocation
  is a resolution-only event, never a metadata mutation
- on-disk geometry matches the declared media; slip window sits inside
  the media extents
- clip geometry serialization byte-exact
