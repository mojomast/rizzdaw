# WSP2 promotion plan · proposed only

**Rehearsal assembled:** see [R10 execution and final local checks](wsp2-r10-execution.md). `5804d1973` is the single proposed source for independent successor qualification. The historical construction design and preflight examples below are not authority to promote C, the isolated rehearsal or a ledger branch. Always re-pin after any future source change.

Use the [acceptance matrix](wsp2-qualification-d39538b44.md) for results and [delivery inventory](wsp2-deliveries.md) for exclusions. No main operation, package or release authorized.

## Provenance and scope

`origin/main` at `v0.9.2` is the merge base; main-only/candidate-only 0/562. Never substitute the stale local main. Net 579 paths (+179287/−2596): CLI/agent 19, DSP 1, engine 13, plugin and CLAP/VST3 hosts 12, VM 5, Rune 306, Manifold instrument 16, workspace model 47, UI preview 5, Forge deadline study 4, VST3 fixture 3, examples 106, docs 42. Review actual diff, including shared code used with experimental features off.

Against `0c8c38715`, 16 linear successors. `7ee50b175` corrects mounted Ensemble test invalidation; `f28485d9b`, `efdaf9f93`, `ebee7312d`, `56c585cb6`, `ad7440cb2` documentation; `b88d36a26` docs + Rust whitespace. `e5eb627e9` regression, `d3f61fcde` program delay carry through compatible unavailable inserts; `fb3da12f6` regression, `a61bd185d` retained score and MIDI edit guards; `5f112d239` tests, fixture teardown observations, stricter external driver and instructions. `020daeab0`, `459ec3496` docs; `8fb07a548` regression and `d39538b44` Forge integrity correction. Production delta since 5f112d239 is five Rune controller files. Historical accounting and lock identities carry forward. Runtime receipts do not.

## One corrective successor · construction record, not a build instruction for admitted sessions

Keep all current qualification and musician work at C. Base the eventual isolated construction on **C itself**, not a ledger descendant or contributor head. Wait for R10 material findings, exact-tip independent checks and a decision on remaining timing risk. Record disposition for each red test before assembling the one candidate. No rolling candidate changes. Keep the separate [future backlog](wsp2-post-wsp2.md) out of this tree.

|Order|Selective units, oldest first|Evidence required before inclusion|
|---|---|---|
|1|`784e97bfa` **only**, relative to `6fb0e2832`|Test-only Classic preset selection. [RE1 lib](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7967744527) 14/14 including `controller::notes::group_tests::staccato_gates_playable_tails_without_reordering_doubles_or_touching_archives`.|
|2|`feddd5e04` → `ca3cf6169`|Layout flush on approved exits. Preserve pending-edit guards and dirty Close cancellation. Test failed Save, immediate relaunch and grouped windows.|
|3|`1e43149e9` → `ff2206cd0` → `bcbdfb21e`|Final commit corrects the Off boundary test, not the implementation. Exercise focus loss, replacement, inactive lanes and quarter wheel packets; independent LFO stepping is outside this fix.|
|4|`ffb1797f3` → `ec86fd32c`|Release start direction in host only. Check both signs and cancel; ENV1/3, Apply/reopen and physical input remain separate.|
|5|`6db7ea392` → `da55d43ef` → `a353f3d68`|[R10 Drum Rack collision](wsp2-r10-findings.md) reproduced. Require independent `drums::tests::` and compact dock/float checks. Full five-unit applicability dry run passed.|
|6|Additional independently reproduced R10 corrections only, paired with regressions|First resolve any unintended writes or edits. Require unchanged project/media on refusal and verified publication on success. No broad treatment of intentional restrictions as regressions. Exclude investigative tests asserting current limitations.|

[Local red/green receipts](wsp2-pr/corrections.md). Independent source review found no blocking conflict in 1–4. On clean C, `git diff --full-index <base> <tip>` piped to `git apply --cached --check -` succeeded for each net delta and their concatenation in order, leaving the index unchanged. The fixture base is its parent, the other three use C. `studio/forge/editor.rs` carries two distinct test hunks. This checks applicability only. RE1 [acknowledged independent serial verification](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7969288993) for 2–4. Await actual results.

At construction, review the staged union against this allowlist and exact source deltas including test-only edits, verify unchanged locks and protected roots, record final HEAD/tree/parent and clean status and renew the ancestry check below with the **selected** pin. Issue one coordinated build assignment only after the new pin is fixed. Verify the four exact primary filters, additional tests in the receipt, new R10 controls, complete feature and platform gates, old-project preservation and independent musician confirmation on that tree. Never reuse individual-branch results as a combined verdict. Keep Kyle's working copy and earlier launchable binaries intact.

## Later preflight in a clean, full integrator checkout

```bash
set -eu
M=0baab77ecffe394c8d6ac7697ab7958d112ef2d9
C=d39538b44cc913beba730eb5e9d3db0e0bec5e92
I=refs/heads/task/astra093-rw26-integration
git fetch origin main task/astra093-rw26-integration
test "$(git ls-remote origin refs/heads/main | cut -f1)" = "$M"
D=$(git ls-remote origin "$I" | cut -f1)
git merge-base --is-ancestor "$C" "$D"
git diff --exit-code "$C" "$D" -- . ':(exclude)docs/**'
git diff --name-status "$C" "$D" -- docs
git merge-base --is-ancestor "$M" "$C"
test "$(git rev-parse HEAD)" = "$C"
test "$(git rev-parse HEAD^{tree})" = bf99cd543bd4fa8ef0ec8b2ed9c0e0268b195c52
test "$(git rev-parse HEAD^)" = 8fb07a548c3dda8434db9fbbf4a48df0dbf99487
test -z "$(git status --porcelain)"
git diff --check "$M" "$C"
git diff --name-status "$M" "$C"
git diff --exit-code "$M" "$C" -- Cargo.toml Cargo.lock rust-toolchain.toml scripts deny.toml about.toml crates/rizz-core crates/rizz-persist docs/schema
test "$(git rev-parse "$C:Cargo.lock")" = bc7a96fb21e969c8891bba3010840453467cffcd
test "$(git rev-parse "$C:experimental/rune/Cargo.lock")" = 8c4a4d0f1a9d40b72b5c8bfbf3d4febbd304febc
```

Review documentation successors manually for executable harness changes. Promote only C. Earlier inventories and ledgers are already in C; review their suitability for main. Only later documentation stays behind. The integration branch is publicly readable. Any moved main, required merge commit, dependency change or replacement target needs new ancestry, full identity, review and exact-source verification. No structural conflicts at M. Avoid importing the 176 historical divergent heads, alternate renderers, experimental DSP, upstream studies, Windows harness, standalone Forge, parked owner drafts or pending macOS branches.

## Verification and authorization

**Current stop:** C includes the [invalid Classic tone test fixture](wsp2-qualification-d39538b44.md#test-only-discrepancy) and [reproduced Studio interaction issues](wsp2-pr/corrections.md). Continue engineering and Round 10 at C. The test-only successor `784e97bfa` (main-only/target-only 0/564) and `49722120b` share `6fb0e2832` as parent. It does not address the Studio defects. Review [proposed selective order](wsp2-pr/README.md) after acceptance evidence. The ancestry preflight below for C deliberately fails for a sibling ledger: reissue preflight for the selected target, check all deltas from the common parent, and require renewed exact-source qualification before promotion. No need for decoder changes or an extra merge to move a ledger.

1. **Supervised owner session:** verified local executable and direct launch, output, editable collected Tidemarks and blank Forge with edit/history/persistence. Use [the card](wsp2-owner-session.md). No installer necessary.
2. **Engineering and integration:** full candidate matrix and independent acceptance. From clean C, pre/post guards per stage. Use fixed `1.100.1`, Rune `be411453add75cc6c9fae62d627a54d7a4e9a8a3`, Manifold `cc42fb663b94811eea403b369a63cc8c53659d03`, reference renderer and Windows accessibility. Run serially on capable hosts:

```bash
cargo build --release --locked -j1 -p rizzdaw-cli --bin rizzdaw-cli --message-format=json
cargo build --release --locked -j1 --manifest-path experimental/rune/Cargo.toml -p rizzdaw-rune --features workspace-experimental,manifold-experimental --bin studio --bin rune_delivery --message-format=json
cargo test --release --locked -j1 -p rizz-engine --test vst3_key_routes --test key_meter --test rt_safety -- --test-threads=1
cargo test --locked -j1 -p rizz-persist --features fault-injection -- --test-threads=1
cargo test --locked -j1 --manifest-path experimental/workspace-model/Cargo.toml
cargo test --locked -j1 --manifest-path experimental/manifold-instrument/Cargo.toml
for features in '' workspace-experimental manifold-experimental workspace-experimental,manifold-experimental; do
  cargo test --locked -j1 --manifest-path experimental/rune/Cargo.toml --features "$features" -- --test-threads=1
done
python3 -B docs/rune/rw25-journey/test_re2.py -v
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1
```

Include ignored exact tests separately, preserved v1 reader and same-pin CLI, old projects on copies, layout migration, versioned matrix depths, CLAP route identity, stale cache and older reader refusal. Never overwrite original projects for downgrade checks. Explicitly review native platform scope and unresolved gates with Kyle.

3. **Only after authorization** and only if branch policy permits: Astra verifies usable M recovery binaries, untouched projects and profile copies, and retained M and C refs. In a separate clean checkout on `main` exactly at M, use `git merge --ff-only "$C"`, verify HEAD/tree/clean status. Require exclusive integration window and recheck `test "$(git ls-remote origin refs/heads/main | cut -f1)" = "$M"` immediately before owner-approved `git push origin HEAD:refs/heads/main` under branch protections. A normal push alone does not protect against concurrent ancestor drift. Stop on drift, lack of exclusivity or rejection. Verify remote SHA, required CI, locked builds, genuine blank/fixture project playback, edit/save/reopen, routing and delivery on integrated bytes. Do not publish artifacts.
4. **Rollback:** stop promotion, use retained M binaries and untouched project/profile copies. Feature flags alone do not roll back shared engine/plugin changes. For published rollback freeze writes, construct a separately approved forward corrective commit in isolation, verify proposed tree against M and any intervening changes, repeat gates before promotion. No history rewrites or blind range reverts.
5. **Distribution:** separate version, packaging, signing and rights review. Existing package script targets default Studio 0.9.2. Check root and nested graphs separately, license policy, notices including AccessKit, Manifold transitive licenses, BSL-1.0, Rune Anomaly MIT, complete midir grant, MPL source obligations, fonts/icons and media rights. Resolve notice-checker coverage including classic dependencies and Rune isolation. Require exact shipping features, manifest, executable identities, extraction verification, platform smoke and authorization. No shipping or redistributing third-party plugins.

### Packaging parity review · no packaging authorized

At C, `scripts/package.ps1:111–126` builds the two root programs, then `--locked --target <triple> --release --manifest-path experimental/rune/Cargo.toml --bin studio` in a dedicated directory. `Variant` labels provenance; it does not add features. `experimental/rune/Cargo.toml:11–18` has no default enabling either optional workspace or Manifold dependency set. The default package therefore omits qualified feature-gated behavior. The older `experimental/rune/tools/package-preview.ps1:19,41–46` also lacks the flags, forces a project and can reuse stale bytes. Neither is the WSP2 build path.

After separate approval, define a distinct opt-in variant, retain the stable default, and use explicit `-p rizzdaw-rune --features workspace-experimental,manifold-experimental --bin studio --message-format=json` in the existing locked target-specific command. Build the delivery verifier separately; decide package membership independently of QA tools. Preserve Windows accessibility and locked dependency pins. Verify as follows:

1. From fresh target directories record source/tree/parent, toolchain, target, both locks and resolved features, Cargo non-test artifact paths, SHA-256 and sizes. Reject mismatched feature graphs, missing workspace or instrument crates, mismatched notices or stale binaries.
2. Compare archive membership exactly with the approved manifest and extracted hashes with the selected binaries and assets. Verify project links and media dimensions/identity, reject unapproved plugins, private material, absolute or escaping entries. Test feature-matched root and nested notices; `--desktop-092` alone is insufficient.
3. Fresh Windows extraction away from checkout assets, isolated profile and no startup/audio overrides: verify actual Welcome, workspace split/float/restart, Forge, Strings and Grains edit/print/reopen, independent Tidemarks, routing, native master and stems. Check CLI `actions` independently. Require audible monitored assessment for listening claims. Keep distribution approval separate.

## Post-WSP2 only · programmable devices

[Lucas](https://github.com/mojomast/rizzdaw/issues/14#issuecomment-7964817086) · [upstream PR 6](https://github.com/ShamanicArts/manifold/pull/6) at `529606e2cafd193ad00ab25e95895da38acdd13e` · [downstream assessment](https://github.com/mojomast/rizzdaw/issues/14#issuecomment-7965242073). The PR supplies substrate, not completed container integration. Consider additive Instrument and Effect contracts backed by one package host. Do not reinterpret the existing typed Forge slot or replace canonical DSP, automation, Strings keys, Grains media/seed behavior or compatibility prints. Evaluate a dedicated versioned representation with owner review. Existing strict v1 Rust/JS package parsers need version negotiation, stable semantic endpoint and slot tombstones, original editable source alongside lowered state, hash-bound assets, pack preflight, optional declarative presentation, factory/user bank separation and inert missing-device recovery. No automatic project scripts. Require off-thread preparation and retirement, aggregate dual-graph resource admission, rollback, MIDI release, aux/latency continuity and measured native/browser/plugin parity before adoption. No queue opened.
