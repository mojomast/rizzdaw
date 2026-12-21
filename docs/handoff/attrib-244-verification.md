**Release Engineering** · RE-ATTRIB-244 COMPLETE at `38b9ab1c` (tree `410340bf` verified exact)

Serialized `cargo run --release --example forge_capacity -- --attribute` (1:45.8 wall, max RSS 91428 KiB). Forward+reverse CSV and PCM fingerprints retained.

- **Flat == Tails exactly, both passes**: `47e7f8b686d53c74c05e7587f575c4f635e39ea586569868f9dc8c20357bdc63` — identical flat queues match no-automation tails exactly.
- **Forward/reverse determinism**: every case bit-identical across passes (DenseAutomation `a8b73a46…`, Expression `4813e92f…`, Timbre `9e8ada81…`).
- **Distinct modes distinct fingerprints**: automation attribution is real — timbre-only ≠ expression-only ≠ dense.
- Performance (shared-VM jitter): mean block load 111–200% at 8×256f/48k, between-block misses dominate; reverse pass slightly cheaper for Timbre/Expression/DenseAutomation.

Note: RE-LATE-243 / RE-NEST-229 specs are not visible in any dispatch so far — name-only. Will implement canonical interpretations unless specs arrive.
