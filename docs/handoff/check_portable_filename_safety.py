#!/usr/bin/env python3
"""RE-PATH-18 — portable preset filename safety.

Windows reserved names, trailing dots/spaces, case and Unicode collisions;
deterministic resolution that never overwrites source files.

Resolver contract (proposed for both hosts; offline reference implementation):
1. NFC-normalize input.
2. Reject/replace characters invalid on Windows: <>:"/\\|?* and C0 controls
   -> replaced with '_'.
3. Strip trailing dots and spaces (Windows silently strips them, creating
   aliasing).
4. Reserved device names (CON PRN AUX NUL COM1-9 LPT1-9), case-insensitive,
   with or without extension -> prefixed with '_'.
5. Empty result after sanitization -> 'preset'.
6. Length cap 64 chars (leaves room for suffix + extension within 255).
7. Collision resolution is deterministic: within a directory listing, names
   are compared case-insensitively AND NFC-insensitively (Windows/macOS
   filesystem semantics); on collision append ' (n)' with the smallest
   n >= 2 that is free. Input order is sorted so output is independent of
   enumeration order.
8. Never overwrite: a candidate identical (case/NFC-insensitively) to an
   existing on-disk name that is NOT itself being written is always
   suffixed; the resolver is pure — it produces a mapping, writes are the
   caller's atomic responsibility.
"""
import json
import sys
import unicodedata

INVALID = set('<>:"/\\|?*') | {chr(c) for c in range(0x20)}
RESERVED = {"con", "prn", "aux", "nul"} | {f"com{i}" for i in range(1, 10)} | {f"lpt{i}" for i in range(1, 10)}
CAP = 64


def fold(name):
    """Filesystem-insensitivity fold: NFC + casefold."""
    return unicodedata.normalize("NFC", name).casefold()


def sanitize(name):
    n = unicodedata.normalize("NFC", name)
    n = "".join("_" if c in INVALID else c for c in n)
    n = n.rstrip(". ")
    stem = n.split(".")[0].casefold()
    if stem in RESERVED:
        n = "_" + n
    if not n:
        n = "preset"
    return n[:CAP]


def resolve(names, existing=()):
    """Deterministically resolve a batch of preset names against existing
    on-disk names. Returns {input: output}; never raises. Pure function."""
    taken = {fold(e) for e in existing}
    out = {}
    for raw in sorted(names):  # order-independent output
        base = sanitize(raw)
        candidate = base
        n = 2
        while fold(candidate) in taken or fold(candidate) in {fold(v) for v in out.values()}:
            suffix = f" ({n})"
            candidate = base[:CAP - len(suffix)] + suffix
            n += 1
        out[raw] = candidate
    return out


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # reserved names
    r = resolve(["CON", "con", "prn.txt", "COM1", "lpt9", "aux"])
    add("reserved-names-escaped", all(v.startswith("_") for v in r.values()),
        f"{sorted(set(r.values()))[:4]}")
    add("reserved-distinct-inputs-distinct-outputs", len(set(r.values())) == 6,
        "CON/con/case variants all resolve distinctly")

    # trailing dots/spaces
    r = resolve(["name.", "name..", "name ", "name. "])
    add("trailing-dots-stripped", r["name."] == "name" or "(" in r["name."], f"{r}")
    vals = list(r.values())
    add("trailing-aliases-deduplicated", len(set(fold(v) for v in vals)) == 4,
        f"four aliasing inputs -> four distinct outputs {vals}")

    # invalid characters
    r = resolve(['a<b>c:d"e/f\\g|h?i*j'])
    v = r['a<b>c:d"e/f\\g|h?i*j']
    add("invalid-chars-replaced", not any(c in INVALID for c in v), f"{v!r}")

    # case collisions
    r = resolve(["Preset", "preset", "PRESET"])
    add("case-collision-deterministic", len(set(r.values())) == 3,
        f"{[r[k] for k in sorted(r)]}")
    # determinism: same input set different enumeration order -> same mapping
    r2 = resolve(["PRESET", "Preset", "preset"])
    add("order-independent", r == r2, "sorted input enumeration")

    # unicode collisions: NFC/NFD aliasing (macOS stores NFD, Windows NFC-ish)
    nfc = unicodedata.normalize("NFC", "café")
    nfd = unicodedata.normalize("NFD", "café")
    r = resolve([nfc, nfd])
    add("unicode-nfc-nfd-deduplicated", len(set(r.values())) == 2,
        f"{r[nfc]!r} vs {r[nfd]!r} — canonically equivalent inputs do not overwrite each other")

    # never overwrite existing on-disk source files
    r = resolve(["existing"], existing=["existing"])
    add("never-overwrite-existing", fold(r["existing"]) != fold("existing"),
        f"{r['existing']!r} chosen instead")
    r = resolve(["existing"], existing=["existing", "existing (2)"])
    add("never-overwrite-skips-taken-suffix", r["existing"] == "existing (3)",
        f"{r['existing']!r}")

    # empty/control-only names
    r = resolve(["", "...", "   "])
    add("empty-names-fallback", all(v for v in r.values()) and len(set(r.values())) == 3,
        f"{sorted(r.values())}")

    # length cap + suffix fits
    long = "x" * 200
    r = resolve([long, long])
    add("length-capped-with-suffix", max(len(v) for v in r.values()) <= CAP,
        f"max len {max(len(v) for v in r.values())}")

    # purity/idempotence: resolved output re-resolved alone is a fixpoint
    first = resolve(["My Preset"])
    again = resolve([first["My Preset"]])
    add("idempotent-on-clean-names", again[first["My Preset"]] == first["My Preset"],
        "clean resolution is a fixpoint")

    report = {
        "item": "RE-PATH-18",
        "input_pins": {"Z": "5dde374f8c07a78a4105e239e4dd97ac9096633d"},
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    failed = [c for c in checks if not c["pass"]]
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
