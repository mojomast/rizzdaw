# RE-FX-174 + RE-PAN-175 — monitor is dry: inserts and pan excluded

Pin `51549a773dc5c5e4a73e20fa0bdb8c9f44dd6d6b`, real `StudioInstrument` path.
**Both PASS — bitwise identical.**

**FX-174**: monitor of a track with Filter+Shaper inserts vs the same
instrument without inserts: 0/10240 samples differ, maxdiff 0, identical
peaks 0.0781. Track inserts are wholly excluded from the monitor — the
monitored signal is the dry instrument, never post-insert.

**PAN-175**: hard-left-panned track vs center — monitor output bitwise
identical in both channels (maxdiff 0); center monitoring is exactly symmetric
(L/R maxdiff 0). Track pan/routing is excluded from the monitor exactly like
inserts: a performer hears the centered dry instrument regardless of the
track's stereo placement.
