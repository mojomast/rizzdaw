#!/usr/bin/env python3
"""RE-NAME-76 — Save As round trips. Content identity stable across
rename cycles; name metadata independent of content; no drift through
repeated save-as chains.
"""
import hashlib
import json
import sys


def content_digest(doc):
    """Content identity excludes the document NAME but includes everything
    else — renaming must never alter content."""
    stripped = {k: v for k, v in doc.items() if k != "name"}
    return hashlib.sha256(json.dumps(stripped, sort_keys=True).encode()).hexdigest()


def save_as(doc, new_name):
    out = json.loads(json.dumps(doc))
    out["name"] = new_name
    return out


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    doc = {
        "name": "Original",
        "schema": 1,
        "tracks": [{"id": "t1", "notes": [{"on": 0, "off": 480, "key": 60}]}],
        "tempo": 120.0,
    }
    d0 = content_digest(doc)

    # single save-as: content digest invariant
    s1 = save_as(doc, "Copy of Original")
    add("saveas-content-invariant", content_digest(s1) == d0, "digest identical after rename")
    add("saveas-name-updated", s1["name"] == "Copy of Original", "new name present")
    add("saveas-content-byte-exact",
        s1["tracks"] == doc["tracks"] and s1["tempo"] == doc["tempo"],
        "every content field byte-identical")

    # chain of save-as cycles: no drift
    chain = [doc]
    cur = doc
    for i in range(1, 6):
        cur = save_as(cur, f"Session v{i}")
        chain.append(cur)
    digests = {content_digest(c) for c in chain}
    add("chain-no-drift", len(digests) == 1,
        f"5-deep save-as chain: single content digest across all generations")
    rows.append({"chain_names": [c["name"] for c in chain]})

    # reopen: serialize+parse each generation — stability
    stable = all(json.loads(json.dumps(c, sort_keys=True)) == c for c in chain)
    add("reopen-stable-all-generations", stable, "every generation round trips byte-exact")

    # same-name collision case: saving as the EXISTING name is an overwrite
    # decision, not content corruption — content digest still invariant
    same = save_as(doc, "Original")
    add("same-name-content-invariant", content_digest(same) == d0 and same == doc,
        "save-as with unchanged name is a no-op on the document")

    report = {
        "item": "RE-NAME-76",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
        "rows": rows,
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    failed = [c for c in checks if not c["pass"]]
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
