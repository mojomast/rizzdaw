# RE-TOOLS-22 — PE module inventory import analysis

Queue item RE-TOOLS-22 (input Z+F, destination Plugin + QA). Result:
**PASS 11/11** — `docs/handoff/check_pe_module_inventory.py`, machine
report `docs/evidence/pe-module-inventory.json`. Synthetic fixtures only.

Capabilities added to the RE offline inventory surface:

- synthetic PE32+ builder + parser round-trip with regular import directory
  (index 1) and delay-import directory (index 13) kept distinct
- machine architecture detection: x86 0x014c / x64 0x8664 / ARM64 0xaa64
- stale platform claim rejection: a module whose machine type contradicts
  the bundle's claimed architecture is a finding
- missing-runtime vs optional-system distinction: vcruntime/msvcp/ucrtbase/
  api-ms-win families classify as runtime surface; kernel32/user32/d3d11
  etc. as OS-provided system; first-party unknowns as application surface
- delay-loaded dependencies recorded separately — optional by design,
  never counted as required-runtime absence
- malformed input fails closed
