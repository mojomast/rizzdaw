# Forge preset-container migration controls (RE-STATE-14)

Byte-exact `.vstpreset` migration controls for the Forge consumer import
path, generated offline by `check_forge_container_controls.py` at Plugin pin
`876a0d09c7c2278dffa0e8f53c49e2d13cc4ce82`. No consumer binary was executed
by RE; fixtures are directly runnable by the host-driven import path.

## Positive migration controls (`positive/`)

- `legacy-flood-lock.vstpreset` — **old program identity**: carries the
  legacy (pre-recipe-identity) Flood Lock session state in both `Comp` and
  `Cont` chunks. Migration contract: the consumer accepts it and restores
  bit-exactly the same audio and program parameter as the exact portable
  state — legacy input must never silently prove exact recipe parity, but
  the mapped-forward rendering must agree.
- `current-rain-chain.vstpreset` — current exact-identity control; restores
  bit-exactly as direct state restore.

Both are byte-identical to the consumer's own checked-in exchange fixtures
(the generator reconstructs them exactly from the pinned portable-state
JSON — validated by the checker on every run), so a host already passing
the upstream fixture test must pass these.

## Negative rejection controls (`negative/`)

Each is a byte-minimal mutation of the current container and must **reject
atomically**: the consumer's serialized state and active render generation
remain bit-identical to their pre-import values. A partial import mutating
either is a migration defect. Expected rejection stages are machine-readable
in `controls.json`:

- `unknown-version.vstpreset` — header version 1→2 (1 byte): rejects at
  `unsupported preset container version`.
- `wrong-class.vstpreset` — first class-ID byte mutated (1 byte): rejects at
  `preset class ID does not match Forge`.
- `corrupt-length.vstpreset` — first chunk-entry size beyond EOF (2 bytes):
  rejects at `chunk range is outside the preset`.
- `corrupt-list-offset.vstpreset` — list offset beyond EOF (2 bytes):
  rejects at `invalid chunk-list offset`.

Every negative rejects at exactly its intended stage in the mirrored parser,
and both positives survive all four targeted stages — the mutations are
discriminative, so passing them proves the consumer reached the named
validation, not an accidental earlier one.

## Validation

```sh
python3 docs/handoff/check_forge_container_controls.py          # validate
python3 docs/handoff/check_forge_container_controls.py --write  # regenerate
```

Container format contract is machine-readable in `controls.json`. Never
regenerate to hide drift; review any diff as a contract change.
