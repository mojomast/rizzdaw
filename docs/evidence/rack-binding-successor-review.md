# RE-BIND-19 — K successor rack binding/print identity review

Successor `580653f93fdc9de493ab85232f58f433eead8946` / tree
`cece610481d134f1fb5eb3b40c005028f6fde812` on `task/nl-rack-print-guard`,
parent exact K `ddf803fa`. Scope per owner direction: downstream binding and
print identity, explicitly mapped bypass compatibility, active re-enable and
malformed mapping failures. Static independent review; **no host run
duplicated** — Linux deferred compilation (5.8/6 GiB admission), so every
compile-level claim below is verified statically against source, and the
test itself has not been executed by anyone yet.

## Verdict: approved in static scope

The production delta is exactly the five lines QA-RACK-16's first fix
direction required, no more: in `RackInputs::read`, an unmapped rack now
errors only when `!rack.bypass`; a validated bypassed unmapped rack is
dormant metadata (`Ok(None)`), contributing no instrument inputs.

## Verified statically

1. **Fail-closed re-enable at the binding layer, not just admission.** The
   negative control flips `bypass=false` in passthrough metadata on an
   already-converted track and binds directly: mappings absent + active rack
   → exactly `"Expected an explicit Forge rack mapping"`. Confirmed the
   string is the exact io error message (custom `io::Error::new` message
   passes through `to_string` verbatim). This is the critical property:
   existing tracks never re-pass conversion admission, so binding itself
   must refuse — it does.
2. **Malformed mappings fail even when the rack is bypassed.** Injected
   `org.rizzdaw.forge-rack = {"version":1}` hits
   `"mappings: expected a named array in a Forge rack object"` before any
   bypass consideration — `Mappings::read` validates first in the mapped
   branch. Confirmed the assertion text `mappings` matches.
3. **Exact test strings match source.** Active refusal
   `"Bypass Rizz Rack before converting to Forge. Use WAV export to include
   the rack."` is byte-identical to `conversion_track`'s error
   (forge.rs:123); malformed prefix `"Unsupported rack:"` matches
   music_rack.rs:177. QA's weak-discriminator finding (`contains("rack")`)
   is fixed — assertions now use `starts_with` on exact strings.
4. **Test API usage type-checks statically** (compilation was deferred, so
   this mattered): `impl ParamCodec for ProjectForge` (forge.rs:421) and
   `impl ProcessorFactory for ProjectForge` (forge.rs:433) both exist, so
   `save_atomic(..., &host, ...)`, `open_project(&save, &reopened)` and
   `compile(&again, &cache, &reopened, &NoPlugins, cfg)` are all
   well-typed; `compile` argument order matches music_rack.rs:396;
   `OfflineRenderer::new(Arc<RenderPlan>, block)` matches offline.rs:43;
   `regenerate` edit closure signature `|_, _| Ok(())` matches
   `impl FnOnce(&mut NativeInstrumentSlot, &mut Vec<Clip>)`;
   `device_available` returns `Some(true)` for forge devices
   (plan.rs:701-705). No static compile defect found.
5. **Refusal ordering / residue by construction.** `stage_conversion` calls
   `conversion_track` as its first step before any publish/staging write;
   `plan_conversion` never writes. Therefore no `forge-*` residue can arise
   from a refusal — covered by construction rather than by directory scan.
   Source byte-identity is asserted twice.
6. **Print identity independence.** For the dormant path `patch.rack =
   None` and `inputs.macros = {}` — the preserved rack metadata contributes
   nothing to print inputs, so `verify` (rebind-and-compare) and
   `regenerate` identities are stable across save/reopen. The test asserts
   rack bytes plus unrelated `vendor.keep` passthrough survive
   conversion → save → reopen → regenerate unchanged.
7. **Explicitly mapped bypass compatibility (static path audit).** Mapped
   racks keep pre-existing behavior: shape validation (one synth-layer macro
   rack, no insert stages) applies regardless of bypass; the
   direct-automation conflict check is correctly gated on `!rack.bypass`;
   `compile` early-returns inert when bypassed; `drives()` is false when
   bypassed. Dormancy is consistent across read/compile/drives.
8. **Render coverage.** compile + OfflineRenderer over the regenerated
   document with a nonzero-output assertion — the live compile/render row
   of the required matrix. new-song seeds bass MIDI via `generate(&spec)`
   (new_song.rs:148), so a nonzero assertion is well-founded; exact
   audibility remains execution-dependent (O2).

## Observations (non-blocking)

- **O1 — mapped+bypassed with Forge-invalid shape.** A bypassed rack that
  HAS Forge mappings but invalid shape (e.g. insert stages) passes
  conversion admission yet fails binding with `"Forge requires one
  synth-layer macro rack without insert stages"`. Safe direction (fails
  before print, clear error), but the message names a Forge requirement
  rather than conversion; pre-existing validation ordering, not a successor
  defect.
- **O2 — execution-dependent assertions.** The test has never been
  compiled or run by anyone (Linux deferred locally; RE scope is static).
  The nonzero-render assertion is plausible but not statically provable.
  QA's native run remains the execution evidence of record.
- **O3 — stranding unchanged.** RE-RACK-12's observation stands: after
  conversion the lane is Forge, the GUI rack guard refuses edits, and the
  preserved bypassed rack becomes frozen metadata unless the conversion is
  rolled back. Linux owns disposition.
- **O4 — coverage gap, not a defect:** the positive explicitly-mapped-bypass
  conversion case (valid mappings + bypassed valid-shape rack → conversion
  succeeds with `RackInputs` present but inert in print identity) is not
  exercised by the successor test. The path is statically consistent
  (mapped branch independent of the fix); recommend Linux/QA extend
  coverage when convenient.

## Constraint check

No merges, no publication, no writes outside RE scope (evidence doc only).
K remains failed/superseded; this review covers only exact `580653f9`.
