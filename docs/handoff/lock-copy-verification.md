# RE-LOCK-133 + RE-COPY-134 — guarded states and collect/move

Pin `22c93038f259896e3110189e815e0c7b64fa8b74`, actual-controller scratch
tests (branch untouched).

**RE-LOCK-133** — locked-track preset replacement refused verbatim:
**"Unlock the track first"**, document bitwise untouched
(Arc-identical); after unlocking, the same assignment is accepted.
Partial scope: locked-lane/pending-gesture/read-only/disabled-slot
sub-cases not all exercised this pass — core locked-track guard verified.

**RE-COPY-134 PASS** — `collect_copy` to a new folder, originals moved
away, reopen: slot patch exact, direct MIDI notes present, further direct
edit accepted. No lost media or wrong-bank behavior observed in scope.
