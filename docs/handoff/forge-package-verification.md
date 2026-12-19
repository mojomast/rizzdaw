# Forge VST3 package verification command

Release Engineering use only. This validates an already produced Plugin bundle; it does not produce a package, authorize distribution or replace host compatibility evidence.

Run the locked runtime inventory in the exact Plugin source checkout (no build required):

```bash
python3 -B docs/handoff/inventory_dependencies.py \
  --root plugins/forge-vst3 \
  --root-package forge-vst3 \
  --target x86_64-unknown-linux-gnu \
  --json "$OUT/forge-inventory.json" \
  --markdown "$OUT/forge-inventory.md"
```

Hash the exact inputs externally and record them in the handoff:

```bash
sha256sum \
  "$FORGE_ZIP" \
  "$OUT/forge-inventory.json" \
  plugins/forge-vst3/Cargo.lock
```

Validate the existing bundle, manifest, module payload identity/platform shape, case-insensitive path collisions, moduleinfo version, notices, locked inventory and externally recorded hashes:

```bash
python3 -B docs/handoff/check_forge_package.py \
  --zip "$FORGE_ZIP" \
  --expected-source-revision "$EXACT_PLUGIN_COMMIT" \
  --require-moduleinfo \
  --inventory "$OUT/forge-inventory.json" \
  --lockfile plugins/forge-vst3/Cargo.lock \
  --expected-target x86_64-unknown-linux-gnu \
  --expected-zip-sha256 "$FORGE_ZIP_SHA256" \
  --expected-inventory-sha256 "$FORGE_INVENTORY_SHA256" \
  --expected-module-sha256 "linux=$FORGE_LINUX_MODULE_SHA256" \
  --json "$OUT/forge-package-check.json"
```

For a Windows module/package row, repeat `--expected-module-sha256` with `windows=<sha256>` and use an inventory evaluated for `x86_64-pc-windows-msvc` with matching `--expected-target`.

Required negative behavior, fixture-proven in `docs/evidence/forge-package-distribution-checker-fixtures.json` and `docs/evidence/forge-package-cross-platform-checker-fixtures.json`:

- wrong module payload: fails `forge-module-payloads-match`;
- wrong moduleinfo/plugin version: fails `forge-moduleinfo-inventory-version-match`;
- missing required notice row: fails `forge-required-notices` and `forge-notice-inventory-version-match`;
- stale inventory/lockfile mismatch: fails `forge-inventory-lockfile-current`;
- swapped Linux/Windows module bytes: fail `forge-module-platform-format`;
- missing Linux or Windows module payload: fails `forge-module-payloads-present`;
- wrong platform/module filename identity: fails `forge-module-identity`;
- case-insensitive archive path collision: fails `forge-package-case-collisions`.

A passing run proves package/evidence consistency only. It does not prove host compatibility, signing/notarization, physical input, realtime safety or publication authorization.
