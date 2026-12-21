# RE-FAIL-155 — stem write failure: no partial set, no overwritten data

Pin `e14d8409b0120b88ada696e9ec5b97d485eac4b4`. Actual-controller scratch test
in the real export harness (branch untouched). **PASS.**

Behavioral results:

1. **Resident-snapshot finding**: deleting the underlying media file before
   export does NOT fail the stem bounce — snapshots are resident in memory;
   the export completes. Media-file loss is therefore not a midway-failure
   vector for stems.
2. **Write failure under existing parent** (read-only parent): verbatim refusal
   `creating temporary stem folder: Permission denied (os error 13)`; after
   the failure: no published `Rune Stems` set, no leftover `.rune-*.tmp`
   staging directory, pre-existing sentinel data intact, zero new entries.

Static chain (for the midway-write case, same code path):
`export_stems_async_to` writes every pass inside a private fresh staging
directory (`File::create_new`, synced per file); the set is published by a
single same-parent directory rename that runs only after the final write and
sync, refuses any existing destination (`Stem folder already exists · retry
bounce`), and `Stage::drop` removes the staging tree whenever publication did
not happen. No partial set is observable at any failure point inside the loop.

Midway injection caveat: in-process write-failure injection midway through
track 2 was not reachable with available harness knobs (no fault-injection
surface in the stem writer); the halfway case is covered by the static chain
plus the behavioral write-failure evidence above.
