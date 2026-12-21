# RE-ROUTE-214 at 74a13c755

PASS — independent probe at `74a13c755a6e95f081a236416aa33fc260d8164b` (real
controller, scratch, branch untouched). Valid stored rack mapping rewritten so
macro 3 owns both `forge.osc1.pos` and `forge.osc2.pos` (unique destinations,
no duplicate matrix slots):

- Control: agreeing bases (both 0.5) apply cleanly.
- Conflict (0.2 vs 0.9): refusal verbatim
  "Macro 3 needs conflicting values. Unlink its destinations or choose another track."
- Document bitwise unchanged on refusal (Arc::ptr_eq); undo depth unchanged —
  no history entry, no partial application.
