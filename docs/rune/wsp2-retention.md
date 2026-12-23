# Qualification evidence custody

## Recovery after workspace or dependency loss

On December 23 the prior integration worktree, its Git worktree registration and cached dependency outputs were unavailable. The common Git objects, branch history, remote revision and a protected preview receipt survived. The missing locations were outside temporary storage. No matching removal event was found in the accessible journal or interactive history. Neither a storage change nor an absent path identifies the actor or cause. This is separate from the historical C exception below.

1. Stop using the affected target. Inventory surviving registrations, refs, source triples, locks, storage classes, owners, free space and independent evidence. Record missing items before creating anything. Preserve leftovers; do not prune stale registrations or recreate missing originals.
2. Compare the recorded head against the remote ref. Use a **new** dedicated checkout at that exact commit; require the original tree, parent, tracked cleanliness, toolchain and lock digests. Inventory sparse inputs before invoking a compiler. Preserve divergent refs for review.
3. Treat a dependency cache as replaceable acceleration only. A missing or mismatched fingerprint invalidates that check. Rebuild only as a new authorized run on a qualified host with locked dependencies and fresh private target. Never present the new executable as recovered historical bytes.
4. Store the checkout registry and manifests outside target and temp roots. At each handoff, reopen each protected object and compare manifest size and digest. Require an independent reviewer and record whether the copy shares a volume. Keep private session material under its original custody. A missing receipt or interrupted copy prevents reclamation.

Applies to every candidate, including failures, partial runs and superseded builds. This procedure does not authorize cleanup, transfer or disclosure.

## Preflight: before the first compiler invocation

1. Allocate a new run ID and dedicated target. Reject an existing run ID, any overlap with a protected target or evidence root, and any unresolved alias. Keep a private, append-only register **outside** worktrees, targets and temp storage. Mark source, target, transcript and evidence locations protected before running anything. The register and the operator's allow-list for disposable build directories must be disjoint.
2. Record branch, actual commit/tree/parent, tracked status, both lock digests, compiler, features, target, profile and build command. Match the assigned triple from the working directory before and after every stage. Stop on drift. Build ordinary applications and test executables separately and identify both via Cargo JSON, including `profile.test`, package and target.
3. Reserve a measured peak build budget plus two retained copies of selected outputs, expected renders, transcripts and an operating margin. If the peak is unknown, measure the corresponding previous lane first. Record free space on each relevant filesystem. Check the serial slot separately; capacity alone never grants it.

## Capture and verify

Record one private manifest row per object. Keep the path mapping, host identities and environment private. Only path-free summaries may enter GitHub.

```text
run_id | issue | head | tree | parent | build_config_id | kind | test_profile
object_id | byte_count | sha256 | storage_class | original_id | copy_id
copy_bytes | copy_sha256 | verifier | verified_utc | protection | exception
transcript_id | transcript_bytes | transcript_sha256 | discovery_id | exit | counts
```

Storage classes: `build-original`, `protected-local`, `independent-storage`, `sensitive-session`, `metadata-only`. Classify a second copy on the same volume as protected-local, never independent storage. No automatic off-host copying. Retain application, test executables, relevant dynamic runtime inputs, locked build metadata, exact selection and ignored lists, command transcript, exit status and retry evidence. Record raw and sanitized transcript identities separately. Hash only finalized files. For sessions preserve copies, original digests and explicit permissions under private custody.

1. Read the original size and SHA-256. Write a fresh, exclusive destination outside the target. No symlink, shared hard link, overwrite or move. Close and flush; re-open from the destination, verify distinct file identity and compare all bytes via size and SHA-256. Recheck the original. Any copy, close, read or comparison failure means **HOLD**.
2. A second verifier must independently reopen the protected copy, recalculate size and digest, compare the manifest against the full set of expected objects, and sign the receipt. Hash the finalized manifest and retain its receipt separately. Keep originals protected during review. Mark missing artifacts explicitly, even when every test passed.
3. Before any future reclamation, require a new explicit owner decision naming exact disposable locations, a second verification after restart and a dry-run inventory proving the set cannot include protected paths or their ancestors. A missing file, unresolved path, incomplete manifest, retained project, sole remaining copy or unknown owner vetoes reclamation. `cargo clean`, target reuse and automatic expiry are not approved evidence procedures.

## Historical C exception

[RE1 original receipt](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-7972310493) · `d39538b44cc913beba730eb5e9d3db0e0bec5e92` · [qualification record](wsp2-qualification-d39538b44.md). The attempted preservation copy failed and the original target was removed. The executable bytes are unavailable. The original test results and reported identities remain historical evidence; independent byte verification, transcript digests for this record and reproduction are not established.

|Executable|Result|Bytes|Reported SHA-256|
|---|---:|---:|---|
|`rt_safety`|19/19|41,814,696|`434a27f5677236efb29ad1b9c8f87c97ede3d42ca47f93462315c942e72624f8`|
|`key_meter`|1/1|41,233,720|`82fbf49a1695c2306bb7084def4d0355cbf1a166c3894f1a29d754554adce4f5`|

Do not reconstruct either artifact. Later results must use a new run ID and have no effect on this exception.
