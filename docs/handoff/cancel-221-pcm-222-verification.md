# RE-CANCEL-221 + RE-PCM-222 at 4acc855ef

**CANCEL-221 PASS**: cancellation landing mid-render (after native blocks are
rendering) surfaces verbatim "Export cancelled", leaves zero partial set and
zero staging residue in the parent, and a retry publishes cleanly.

**PCM-222 PASS**: mixed MIDI/drum/pan project full delivery — the stereo
master is **bitwise** the sum of the post-fader track stems (max diff exactly
0.00e0 over both channels, Master + Ballast + Drum Rack), master non-silent
(peak 0.385). Post-fader tap parity exact.
