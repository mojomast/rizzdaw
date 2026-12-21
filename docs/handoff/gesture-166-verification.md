# RE-GESTURE-166 — pending gesture and disabled instrument guards

Pin `22c93038f259896e3110189e815e0c7b64fa8b74` (input T exact).
Actual-controller scratch test (branch untouched). **PASS.**

1. **Pending gesture**: preset replacement during an open gesture refused
   verbatim **"Finish the current edit first"**; document remains Arc-identical —
   zero partial writes.
2. **Disabled instrument**: `set_forge_enabled(false)` then replacement refused
   verbatim **"Enable Forge before applying a preset"** — no substitution, no
   silent re-enable, no partial state.
3. Undo stack consistent throughout (undo after the disabled case restores).

Completes the RE-LOCK-133 residual guard cases.
