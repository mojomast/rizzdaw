# RE-JUMP-173 — held octave through seek under set_transport

Pin `51549a773dc5c5e4a73e20fa0bdb8c9f44dd6d6b`, real `StudioInstrument` path.
**PASS.** Held octave (60+67): pre-seek peak 0.1479, first post-seek block
already non-silent at 0.1027 (no gap/restart), sustained post-seek 0.1027;
backward seek to zero likewise survives at 0.0955 (natural envelope decay).
Live voices survive transport jumps in both directions with no release,
retrigger or silence.
