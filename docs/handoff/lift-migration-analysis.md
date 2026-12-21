# RE-LIFT-126 — cross-loader migration fixture analysis

Queue item RE-LIFT-126, source-pinned at `2c66bdcb` (crates/rizz-persist
/src/mapping/native.rs). Static contract verification against the actual
loader source; the runtime behavior is additionally consumer-verified by
RE-LIFT-66 (real lift_load harness at Plugin pin).

The lift/decode contract:

1. **Unsupported/future versions**: `decode` returns `None` unless
   `version == 1` and exactly the four expected fields are present — a
   future or unknown marker never lifts, remaining inert passthrough
   that survives unrelated saves byte-exact (verified by the persist
   native_slot suite 5/5: "ambiguous or over-limit patch stays opaque
   across an unrelated save").
2. **Current effective slot**: a well-formed v1 marker lifts to the
   modeled `NativeInstrumentSlot` only if `accepts_forge` holds; the
   extension key is removed on lift so the wire form is canonical.
3. **Ambiguous identity**: global identity is checked once across all new
   and existing slots — any ambiguity leaves the ENTIRE set as inert
   passthrough; no winner is ever selected by display order.
4. **Save-side symmetry**: a patch that would not decode back to the
   exact modeled snapshot (non-canonical or duplicate keys) is refused at
   write time rather than written.

Supersedes-in-part the QUARTET-125 artifact finding: the macro-lane save
rejection is now guarded (`macro_lane_save_guard` 1/1 at 2c66bdcb).
