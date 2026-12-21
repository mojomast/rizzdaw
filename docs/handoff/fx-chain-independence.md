# RE-FX-80 — EQ/reverb order, bypass independence, lane binding (fallback)

Queue fallback RE-FX-80 at correction pin `a316986977719281db8b148be327d3d8be164971`,
actual controller scratch test (branch untouched). Result: **PASS 1/1.**

Two independent tracks with identical EQ→reverb chains:

- chain order exact and equal across both tracks (Equalizer at 0, Reverb at 1)
- bypass on A's EQ never touches B's — independent per-track state
- curved automation lane (Shape::Curved points) binds exactly A's reverb —
  zero leakage onto B
- save-copy reopen: order, bypass states, lane binding (device identity,
  point count, curved shapes) all exact

Scope note: no track-duplication API exists in the lib controller — the
independence check uses two independently constructed identical chains,
which is the strongest available consumer-side proxy. Track duplication
proper is a studio-level command.
