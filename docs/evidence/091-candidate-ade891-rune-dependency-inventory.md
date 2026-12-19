# RizzDAW dependency and license inventory

**INVENTORY FAILED** — metadata/checksum completeness as of 2026-12-17T21:36:24Z. This is not a license-compliance approval; cargo-deny remains the authoritative policy gate.

| Field | Value |
| --- | --- |
| Root packages | rizzdaw-rune |
| Target triples | x86_64-pc-windows-msvc |
| Host triple | x86_64-unknown-linux-gnu |
| Cargo | cargo 1.100.1 (3acc79c0c 2026-11-05) |
| Cargo.lock SHA-256 | `784d539d1bdc7fd99cf59d4c2d9807e87c65c88c281b389436d9577451ecb838` |
| Packages | 252 |
| Dependency scopes | build: 18<br>compile: 21<br>root: 1<br>runtime: 221 |
| Policy gate | cargo deny check licenses bans advisories |

## License expression counts

| License expression | Packages |
| --- | --- |
| (MIT OR Apache-2.0) AND Unicode-3.0 | 1 |
| 0BSD OR Apache-2.0 | 1 |
| 0BSD OR MIT OR Apache-2.0 | 1 |
| Apache-2.0 | 4 |
| Apache-2.0 AND MIT | 1 |
| Apache-2.0 OR MIT | 20 |
| Apache-2.0 WITH LLVM-exception | 1 |
| Apache-2.0/MIT | 1 |
| BSD-2-Clause | 1 |
| BSD-2-Clause OR Apache-2.0 OR MIT | 2 |
| BSD-3-Clause | 3 |
| BSD-3-Clause AND BSD-2-Clause | 1 |
| BSD-3-Clause OR Apache-2.0 | 2 |
| BSL-1.0 | 2 |
| CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception | 1 |
| CC0-1.0 OR MIT-0 OR Apache-2.0 | 1 |
| ISC | 1 |
| MIT | 33 |
| MIT OR Apache-2.0 | 125 |
| MIT OR Apache-2.0 OR Zlib | 2 |
| MIT OR Zlib OR Apache-2.0 | 2 |
| MIT/Apache-2.0 | 2 |
| MPL-2.0 | 14 |
| Unicode-3.0 | 22 |
| Unlicense | 1 |
| Unlicense OR MIT | 2 |
| Zlib | 2 |
| Zlib OR Apache-2.0 OR MIT | 2 |
| Zlib OR MIT OR Apache-2.0 | 1 |

## Findings

| Severity | Code | Package | Detail |
| --- | --- | --- | --- |
| error | unexpected-source-kind | naga 30.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | parley_engine 0.12.0 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | procwatch 0.1.0 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-core 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-edit 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-gpu 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-image 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-justify 0.1.0 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-motion 0.1.0 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-paint 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-present 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-preview 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-render 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-spell 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-staging 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-taffy 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-text 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-tiny-skia-path 0.11.4 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | rune-transfer 0.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | wgpu-hal 30.0.1 | dependency source kind 'git' requires explicit release review |
| error | unexpected-source-kind | winit 0.30.13 | dependency source kind 'git' requires explicit release review |

## Git sources requiring release review

| Package | Version | License | Pinned source |
| --- | --- | --- | --- |
| naga | 30.0.1 | MIT OR Apache-2.0 | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| parley_engine | 0.12.0 | Apache-2.0 OR MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| procwatch | 0.1.0 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-core | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-edit | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-gpu | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-image | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-justify | 0.1.0 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-motion | 0.1.0 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-paint | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-present | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-preview | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-render | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-spell | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-staging | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-taffy | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-text | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-tiny-skia-path | 0.11.4 | BSD-3-Clause | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| rune-transfer | 0.0.1 | MIT | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| wgpu-hal | 30.0.1 | MIT OR Apache-2.0 | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |
| winit | 0.30.13 | Apache-2.0 | git+https://github.com/anomalyco/rune.git?rev=be411453add75cc6c9fae62d627a54d7a4e9a8a3#be411453add75cc6c9fae62d627a54d7a4e9a8a3 |

## Packages with multiple versions

| Package | Versions |
| --- | --- |
| hashbrown | 0.16.1<br>0.17.2 |
| miniz_oxide | 0.8.9<br>0.9.1 |
| rustc-hash | 1.1.0<br>2.1.4 |
| syn | 2.0.119<br>3.0.10 |
| windows-link | 0.101.0<br>0.2.1 |
| windows-sys | 0.101.0<br>0.52.0<br>0.61.2 |

The complete machine-readable package list is in the JSON inventory. cargo-deny remains the authoritative license/advisory/ban gate.
