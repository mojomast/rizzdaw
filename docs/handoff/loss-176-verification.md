# RE-LOSS-176 — monitor cancellation after control burst

Pin `bcd2735a8be6e099c9806426ade4c4349539e7a5`, real controller monitor harness.
**PASS.** Sounding note + control burst of Wheel events filling the 128-slot
ring: the 129th batch refuses wholesale (slots stay 128, no prefix published).
The refusal cancels the already-sounding voice: first mixed block carries only
the short panic-fade tail (peak 1.67e-3), all subsequent blocks exactly 0.0 —
no stuck voice. Recovery confirmed: a fresh attack sounds again immediately.
Cancellation therefore covers control-only bursts, not just note-loss batches.
