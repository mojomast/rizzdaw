# Studio guarded save baseline (#207, #208)

Source review at `d10308dd8`. The issues describe `0baab77e`. In S1,
`studio/session.rs` still calls `save_in_place` → `SaveTarget::save` on the
UI thread. `controller/save.rs` now names backups with a sanitized song label,
short family hint, UTC and UUID. It copies pinned prior bytes, syncs, hashes and
publishes create-new beside the song; it doesn't compress the backup again.
The next generation still goes through `publish_snapshot`, verified atomic
serialization, staged capture, replacement guard, platform identity checks,
rename and post-check. No retention bound here. Even a clean save does work
before the early return. A late refusal can leave both backup and stage.

## Replay from repository root (Rust 1.100.1)

```sh
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::save::tests:: -- --test-threads=1
cargo test --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::save::tests::probe::repeated_growth -- --exact --ignored --nocapture --test-threads=1
cargo test --release --locked --manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --lib controller::save::tests::probe::guarded_latency -- --exact --ignored --nocapture --test-threads=1
```

Require nonzero test counts (one each for exact filters). No timing or runtime
results claimed yet. Use disposable local temp space with hard links. On Windows
repeat on normal and slow volumes in separate PowerShell sessions, setting
`$env:TMP` and `$env:TEMP` to the same existing short writable directory on each
before launching; verify printed case paths. On Unix set `TMPDIR`. Record SHA,
OS, filesystem, device, free space, profile and all seven sequential samples
per case (first, median, max in µs). No cache flush. Only the blocking guarded
call is timed, excluding edits, setup and independent final reopen. Cases are
synthetic proxies: 1/24/96 tracks with 0/1/32 MiB of deterministic opaque
extension text. They exercise persisted state size, not live plugin capture,
UI event latency or a representative project distribution. Null audio.

Growth counts logical sibling bytes at 1/10/100 changes, compares every prior
generation including duplicates after a clean save, and reopens with imported
audio present. This characterizes current behavior; revise when retention is
approved. The ordinary tests include real guard contention after staging,
reopening both artifacts, retry after another edit, and a separate delayed
acknowledgment model using real snapshot publication and undo history. The
model does not run an asynchronous replacement. Contention isn't power loss,
disk exhaustion, failed sync or a post-rename failure. Test moved media with
the absolute source unavailable separately before any directory change.

## Decision gates

- Keep legacy and current siblings. Names, project IDs (shared by Save As),
  family hashes, timestamps and even identical contents cannot authorize
  deletion. Resolve #43/#22 first: exclusive publication, durable creation
  provenance scoped to the source lineage, stable directory and file identity,
  and race-safe removal on each platform. Reject aliases, redirects, replaced
  entries, unknown or pinned copies; skip on uncertainty. Only after verified
  replacement consider a configurable newest-N by committed sequence, under
  writer coordination. Cleanup failure is a separate warning: a strict cap
  cannot be promised under failure. Prove relocation, repair and Windows
  sharing first. Do not mix checkpoint discovery or move relative media bases.
- Keep plugin commit/capture on UI. Retain the exact history Arc **before**
  capture (live plugin state can produce a different serialized Arc), extensions,
  session token, revision, source and request ID. Audit generated media and
  admission for immutable worker inputs. Transfer exclusive target/pins to one
  job, preserving all generation, digest, guard and sync checks. A generic
  background write cannot replace this protocol. Keep the existing non-CAS
  rename window explicit, particularly Windows pin release.
- Show pending state; coalesce Save into a fresh capture after completion;
  defer Save As, switch and quit, rechecking dirty prompts before proceeding.
  Apply success once for the matching session/path/job, advance the target to
  the verified disk generation, and mark only the captured **history** snapshot
  saved. New edits and plugin changes must remain visible. Never apply stale
  completions to another session. On ambiguous post-rename failure invalidate
  authority and reverify before retry; retain recovery copies. Require controlled
  interleavings, outside writers, worker loss, close and Windows slow-drive UI
  responsiveness evidence before enabling.
