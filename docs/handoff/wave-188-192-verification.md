# RE wave 188–192 — wet-routing mirrors at 3210bc9fa

All scratch actual-consumer tests in the warm target at
`3210bc9fa2d7a5397094f4ace04557317a161b7d`, branch untouched.

**RETURN-188 PASS** — native Reverb insert tail after key-up: rings smoothly
through the open stopped window (0.035 decaying to inaudible ~1s), never a
hard gate click; post-2s residual is the insert's own ring-out downstream of
the monitor gate, exactly as designed — the two-second window gates monitor
input, not insert ring-out. Bus never wedges.

**DETACH-189 PASS** — undo of the track creation during pedal sustain:
completes without panic, the monitor lane never wedges (post-undo input
accepted), redo restores cleanly. Note discovered constraint: live keyboard
batches must be all sample-0 (`Live keyboard events must target the next
block` verbatim otherwise, with cancellation) — equal offsets preserve order.

**METER-190 PASS** — hard-left track pan: right channel exactly 0.0, left
carries all; master volume floor attenuates monitor to 2.5e-6; track mute
exactly 0.0 after mixer smoothing (one block) — gating exact, no leakage.

**DUCK-191 static PASS** — render.rs: monitor mixes into the owning track's
l/r BEFORE `run_chain` processes inserts and before any downstream taps;
since key/sidechain inputs read track graph output, monitored audio is in the
sidechain key path by construction (transitively proven by the wet insert
routing tests: inserts receive the monitor). Residual: no dynamic cross-track
ducking harness — flagged as residual, static evidence is structural.

**STEM-192 PASS** — live monitor performance commits nothing: clips and clip
passthrough bytes byte-identical before/after (1 clip/153 bytes baseline
unchanged); offline compile reads only committed clip passthrough — no
monitor-to-document path exists.
