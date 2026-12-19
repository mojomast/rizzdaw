# 0.9.1 preparation · project interchange with 0.9.0

The released reader can play a Forge compatibility print and save a mix edit
without discarding the source patch. The preview can then edit the patch,
retain the score and routes, and produce a new backing WAV. This check covers
the projects below. Keep the entire project directory, including audio.
New built-in device types and routing v2 require a reader that supports them.

## Reproduce

Build each CLI in a separate clean checkout and target with
`cargo build --locked --release -p rizzdaw-cli`. Use Python 3.12+ to read
extensible PCM. Provide the candidate's examples and a **new** output path
outside both checkouts. On Windows, use the two release `.exe` files.

```sh
python3 -B -W error docs/handoff/check_091_compat.py "$OLD_CLI" "$CANDIDATE_CLI" examples "$OUT"
```

Preserve `inputs.json`, `manifest.json`, `renders.json`, `success.json` and
the per-command logs. A failed run retains the failing projects and details.
Compare within the same host: the check does not require cross-OS equality.

## Linux run · 2026-12-17

Rust 1.100.1, release debug disabled, Python 3.13.5. Two independent release
builds, both before the workspace version bump; identify them by hash.

| Source | CLI SHA-256 |
|---|---|
| `745e4ab7b9a8dacdb54354b0b149d28aeaf4f8f8` (v0.9.0) | `844eb7f5257d4c65fc4b67e4e1269afadbfa62d87dd356139813a912caaf3e94` |
| `405340f3e6e8101263a3b70c8591ad6bb5bd4bd8` (preview) | `10db18fbfb8cb3ebc2cbed9e3881bc42eb394dd50a0cda01686059aa5eeca893` |

The initial four round trips passed eight WAV comparisons. An expanded
probe correctly refused to replace an unknown instrument, but the harness
expected the error text for a different action. The saved error was
`Cannot replace an existing instrument`. The final checker tests both
actions, including the distinct `wobble` diagnostic, with exact error
objects and exit 64. It verifies refusal leaves the project folder intact.

**Final run:** 52 CLI calls, including four expected refusals. All 14 pairs
of 48 kHz stereo PCM24 WAVs matched byte for byte, using four bars and
512-frame blocks. Both `.rizz` and `.rizz.json` followed the same path:

- Afterglow: retain the original routing, media, track, clip and device
  identities, including a disabled gain/pan insert and nested unknown data.
- Prism Relay: apply a mix edit with each CLI. On return, change `osc1.pos`
  to 0.62 and reopen. Require a new render key, backing digest and output
  audio, with unchanged source files, score events, slot and matrix routes.
- Future instrument envelope v99: retain unknown data through both readers,
  play the original print and refuse both attempted instrument edits.

Verified the manifest and its 291 entries. Manifest SHA-256
`f23c027a94369a7251f1c7b3a564d76b6b0c5c2fc016ece46a3c4c0357f9bb85`.
Native Windows execution and the final packaged candidate remain to be checked.
