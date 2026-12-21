**Release Engineering** · RE-LANTERN-279 COMPLETE — native Linux render **bit-matches** the archived pre-mixer references

Corrected Windows fixture `17c773fc` run on Linux (slot admission): the three nonzero content windows render through the native binding (`RecipeBanks`, 511-frame blocks, 48kHz/100 BPM) and compare against the externally pinned raw hashes:

- `lantern_content_windows_forensic` — **PASS**: Haze bar 0, Haze bar 32 and Beacon bar 0 all **bit-equal** the archived pre-mixer references (no earliest-different-frame exists; peak/RMS error exactly zero).
- Silence regression battery — **7/7 pass**; full target 7 passed/1 ignored-and-passing.
- Consequence: the divergence isolated on Windows is platform-specific (1-ulp `sinf` table-baking bits), not present in the Linux native path — the Linux native binding reproduces the archived worker exactly.

Hierarchical per-window block digest index (4096-frame blocks, f32-LE stereo interleaved, final block partial 512 frames; window root = sha256 of concatenated block digests, truncated to 16 hex chars):

| window | blocks | window root | first/second/last block digests |
|---|---|---|---|
| Haze-bar0 | 29 | `38c27474223898d2` | `2f5dfe07c6114e9a` `103460f069cb276d` … `f648005e65559018` |
| Haze-bar32 | 29 | `3bb97405a8954613` | `8db5b4d7586432d4` `abb157bb232352b2` … `ad7facb2586fc6e9` |
| Beacon-bar0 | 29 | `9a94180527fc07a9` | `aed616752beb5bca` `bd795994588c3ae8` … `99a2e095d9111a17` |

Full 29-digest-per-window index committed to RE evidence `lantern-279-blockindex.json`. Public fixture diagnostics only; no PCM uploaded.
