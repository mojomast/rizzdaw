# Manifold receipt preflight

From the RizzDAW root, supply one authorized, already local upstream checkout
at the exact [corrected PR revision](https://github.com/mojomast/rizzdaw/issues/14#issuecomment-8001711109) per invocation:

```sh
python3 -B docs/rune/manifold-proof/replay.py 8 /path/to/manifold-pr8
python3 -B -m unittest discover -s docs/rune/manifold-proof -v
```

Python 3 stdlib and local Git only. Exit 0 means the origin, HEAD, tree,
target and listed fixture bytes match, including negative inputs, and the
target contains at least the receipt count of distinct `#[test] fn` candidates.
Only those files are checked for local edits. Static discovery cannot establish
which tests compile or run. Optional `--log FILE` checks a previously captured
plain combined single-target Cargo log for named successes and matching counts;
its provenance and exit status are not authenticated. Self-tests use disposable
synthetic repositories and transcripts.

PRs 8–11 cover upstream instrument, effect, DSP validation and package round-trip
pilots. PRs 12–13 are **proposed** pack requirements and preset bank sidecars.
Matching runaway gain, malformed/newer package, unavailable/conflicting pack
and mixed preset fixtures proves input identity only, not runtime refusal or
quarantine. Neither behavioral parity nor compatibility with Studio's pinned
`cc42fb663` follows from this check. No adoption is implied.
