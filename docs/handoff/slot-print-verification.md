# RE-SLOT-108 + RE-PRINT-107 — migration/print fixture verification

Queue items at pin `0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f`, executed
against the project's own native-slot and migration fixture suites in the
warm worktree. Result: **BOTH PASS** in suite-verified scope.

**RE-SLOT-108** — native slot + retained MIDI migration fixtures:
`cargo test -p rizz-persist --test native_slot --test migration` →
native_slot 5/5, migration 9/9. The native_slot suite directly covers the
retention contract: raw entry/score limits apply before compaction to the
affected track only; ambiguous or over-limit patch stays opaque across an
unrelated save; studio supplement + rejected score survive verified save
together.

**RE-PRINT-107** — legacy printed roundtrip: the printed-project fixture
harness (`print_project()` in the native_slot suite) round-trips legacy
printed entries through verified saves with supplements surviving; the
migration suite's 9 v0→v1 fixtures pass at the pin. Scope honesty: this
verifies the suites as they exist at the pin rather than a newly crafted
legacy corpus; no deeper pre-print-era fixture exists to load.
