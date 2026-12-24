# Large assets

The limit is **10 MB (10,000,000 bytes) per Git blob**, including generated and binary
files. Run `python3 tools/check-assets.py --base origin/main` before pushing.
It scans HEAD, the staged tree and each incoming commit (including a file later
deleted). On a shallow clone fetch the base and its history first. The reviewed
baseline at `907ba411` has seven exceptions. Their path **and** blob ID are
pinned in `tools/large-assets.txt`; even replacing one at the same path needs
a new review if the replacement exceeds the limit. Document provenance,
license, size and why a smaller fixture
won't suffice when asking the owner to approve an exception.

**Windows 0.8.3 acceptance capture (owner approved 2026-12-14).** The
[release record](evidence/windows-production-083.md) identifies the NightDrive
Studio and plugin browser screenshot committed in `bce461b`. Preserve the
published full-resolution evidence so the browser entries and arrangement
remain legible and directly comparable. The repository's MIT/Apache-2.0
contribution terms apply. Approval covers only `docs/evidence/acceptance-gui-arrange.png`
at blob `3c30a88f54f315d99845b555ef397b91786f4eb6` (5,888 × 2,160,
2,984,682 bytes; SHA-256 `8a97e6c941006e837dd276a89f9102fe93fd8f8335f0b13212b022c834e44f08`).

Proposed: keep editable scores, deterministic generators, small fixtures and
checksums in Git. Publish generated packs, long recordings, MP3s and renders as
versioned release downloads with SHA-256 manifests, license and build instructions.
Make downloads explicit; an offline checkout must still run core tests. Where
large originals actually need source revision history, budget storage/bandwidth
first, then track only the agreed paths via Git LFS before their first add.
Verify the LFS objects are retrievable in a fresh checkout and portable package.
Don't migrate old Git history. Keep the current website self-contained until
an approved asset pipeline can stage and verify its downloads.
