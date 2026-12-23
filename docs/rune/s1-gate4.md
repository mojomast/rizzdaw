# Gate 4 · independent engineering replay

`task/astra093-s1-gate4-intake` `12e98f99b0395ec44d11aceac7222a8167c78aec`, tree `cf66c610288e7cfb6340f003ee6aadddc8c58fca`, parents `d9a09a1d6d0e55b19c4d79b9e75c6cd03c967f81` and `3ea8a3f43331d629c8ea5fcf50e7670e1670e9df`. S1 integration `e1005a13ad0236eafe323f1897553bc42f809de5` has this exact tree.

|Delivery|Merge|Disposition|
|---|---|---|
|[P1](https://github.com/mojomast/rizzdaw/pull/209) `task/s1-producer-p1` `cfe289153b3b780d0eaba02eb746b67f12129c3c`|`6341daf718d585e9745f009ed60ca3b45dc0677a`|Includes Return and explicit focus handback; 18 Studio + 20 controller tests.|
|[I4](https://github.com/mojomast/rizzdaw/issues/99#issuecomment-8001428948) `task/s1-instruments-i4-strings-ui` `6baa1a4d3eaeb769761c3b25bff6d0eb962dacfa`|`d9a09a1d6`|Preserved both complete appended test blocks against identical S prefix. 29 native-part tests including I3, silent Bow, Apply, Discard and reopened PCM.|
|[I5](https://github.com/mojomast/rizzdaw/issues/82#issuecomment-8001711537) `task/s1-instruments-i5-grain-sources` `3ea8a3f43`|`12e98f99b`|Kept recipe recall above paged donor enumeration; 62 Grains/relink tests including 32-clip paging and interruption, plus legacy reader. Large inventory frame cost remains open.|

**130/130 distinct targeted passes.** Linux, Rust 1.100.1; locked offline `cargo build --bin studio` and `cargo test --no-run --lib --bin studio`, both with `--manifest-path experimental/rune/Cargo.toml --features workspace-experimental,manifold-experimental --message-format=json-render-diagnostics`. Warm 34.16 s + 45.85 s. Guarded triple, both locks, tracked cleanliness; Cargo-selected copies verified independently. `--list` versus `--ignored --list`, then `--exact --test-threads=1` in isolated profiles. Full repository, Windows, native hardware and listening gates remain open.

|Artifact|Bytes|SHA-256|
|---|---:|---|
|Ordinary Studio debug|284347376|`a9870f25d3342ec56447ccbcdefec7fb63b68bc976a6b6b929014cb95da96bcd`|
|Studio test|225022304|`80a285a78f3b77b0175abe844e7c55b6571e2290348b7d3510a2099264b6f9eb`|
|Library test|74648240|`0802e3a0174fe24035a3b90f277f20d26608aae97fc4af1e6b711573aacfd4d9`|

### Ordinary journey

Three checksum-verified launches under isolated Linux Xvfb and null audio, all exited successfully. Blank project → four Gold Finch notes, applied cutoff 3.10 kHz → 310 Hz → Drum Rack Variation → Channels Copy → Piano Roll added a fifth note to the copy. Native Mixer float, drum fader −3.82 dB and redock. Printed and restored a four-note Strings part, revised pick and printed again. Grains recalled `60 65 67 72`, reprinted `60 63 67 70 72` separately at 71.25% instead of 23.75%. Two-point pan automation and a −12 dB post-fader send to Return 1. Ctrl+S followed by another edit retained Edited. Saved again; cold reopen restored −8.12 dB on Audio 6, drum gain, routing and automation. Collected seven media files, relocated the folder and made original directory unavailable. Fresh process recovered the revised recipe and 310 Hz cutoff. Independent PCM check: master and five stems, each 768000 stereo frames at 48 kHz, 24-bit, nonempty and unclipped; master peak −2.416 dBFS. Euclidean preview was reached but commit not established. The GUI sequence alone does not prove a concurrent save race; see the separate #208 worker tests.

### Admission lane

CP4c [independent findings](https://github.com/mojomast/rizzdaw/pull/9#issuecomment-8001613614): seven destinations and automation audible numerically; Space wrongly starts transport on focused Forge, and switching to PRINT without backing silences MIDI. **Hold CP4c.** Matrix Macro 8 modulation is distinct from rack ownership. Rune lacks rack assignment; CLI can preconfigure ownership. Track as authoring gap. Null audio preview capture and Linux AT-SPI remain unverified.

`task/astra093-r12-cp4d` `1951cd6227ae0e7ab72622fcae393498f071855f`, tree `33c3f20c4e5e6c5ecc98e7da767cbc07fd217fae`, parents `c365aaf913ae061c6463ad9bdffe7f36b59ce8ac` and `2e9c89ca16eadd0611d7387b3a7caa9de56de1c1`, both directly off C. Same build protocol. 3/3 controller and 6/6 mounted targeted passes. Direct MIDI refuses unverified PRINT without a history entry; verified backing retains undoable switching. On focused bypass the first Space/Return reaches the press handler, repeat is consumed. [RE1 requalification requested](https://github.com/mojomast/rizzdaw/issues/35#issuecomment-8001956274).

|Artifact|Bytes|SHA-256|
|---|---:|---|
|Ordinary Studio debug|283706528|`682d532b0ae19688d629ec87438a6ca887081ff1f0d8b9d4d2da4fc108c89d5b`|
|Studio test|223918296|`b3653b7705c86459c9d339c9f4f2bc122b8a7c27e97436d4b30a537be7a65160`|
|Library test|73590512|`c0578967baf899581d153367ea074861ff5fadad467691ea89a395198000bd44`|

Further CP4d exact replay: 33 Forge controller/transport/stem and six audition cases passed, including two repeats from the nine above. **46 unique passes** across both runs. Independent ordinary CP4d qualification remains the admission gate.

### Successor crossing candidate

**Gate 4b ordinary Forge check:** Two checksum-verified launches of `f6a695d59` under null audio. On a four-note Gold Finch track without backing, pointer, focused Space and Return each produced “PRINT unavailable: no verified audio print. Live MIDI remains active.” Space did not start transport; switching attempts during playback did not stop it. Saved, quit and reopened with four notes and LIVE retained. The pattern placeholder was silent, but the exported instrument stem and master matched byte for byte: 384000 stereo frames, 48 kHz, 24-bit, 285496 nonzero channel samples, peak −28.64 dBFS, RMS −50.53 dBFS. This covers direct MIDI only. Verified-print switching, hardware listening and RE1’s independent CP4d qualification remain separate.

**119/119 targeted**: 3 PRINT, 6 focused UI, 64 Grains/relink, one preceding-reader crossover and 45 session/float lifecycle checks. Integrated as `3b4ee6c1e9bc9203c8e42ef89d4bc3ab9970477e`; differences from candidate limited to documentation.

`task/astra093-s1-gate4b` `f6a695d59574a14348d6bf99f754f7182bd3ea61`, tree `ae2106d4b47913c6d282837f8e33ab1126c95f97`, parents `0c8680995e67ea81361126008ba89da244b778a4` and `96fbe82b5c85a8d301b872a92ee41f06b7deb856`. Includes CP4d, I6 and test-only #208 timing. Built ordinary Studio (284349496 bytes, `afa124d03303a3afcf731f4a8ec626e533261c8f87e7cd5d433fc38e1089e3b3`); Studio test 225143664 bytes `1074696526db222bac36e7836782be097b481b43ea3fe17ca5b90ef5b6cd85b1`, library test 74686200 bytes `971a58158a52e71adce6fce77b76a67a480ac5050524254e6bc20d18a32abe1b`. Separate ordinary journey required; Gate 4 delivery above belongs to its own SHA.
