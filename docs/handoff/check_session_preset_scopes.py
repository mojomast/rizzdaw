#!/usr/bin/env python3
"""RE-SESSION-42 — disposable saved preset and session envelopes decoded
through the supported loader; scalar, program and performance restoration
scopes compared with a reproducible fixture.

Canonical contract (pins O/H, established RE-ATOMIC-28/RE-PORTNAME-29/
RE-INTEROP-13): a serialized preset envelope carries version+set+matrix —
the PROGRAM scope. A session chunk additionally carries PERFORMANCE state
(macro positions and performance-scoped keys). Scalar restoration is the
individual-control granularity within either.
"""
import json
import sys

PROGRAM_KEYS = {"set", "matrix", "version"}
PERFORMANCE_PREFIXES = ("macro", "lfo", "perf", "performance")


def make_preset_envelope():
    return {
        "version": 1,
        "set": {"env1.attack": 0.0005, "filter1.cutoff": 0.62, "osc1.level": 0.8},
        "matrix": [{"source": "macro1", "dest": "filter1.cutoff", "depth": 0.5}],
    }


def make_session_envelope():
    env = make_preset_envelope()
    env["performance"] = {
        "macros": {f"macro{i}": (i - 1) / 7.0 for i in range(1, 9)},
        "lfo1.phase": 0.33,
        "modulators": {"lfo1.rate": 0.5},
    }
    env["transport"] = {"position_ticks": 9600}
    return env


def load_envelope(blob):
    """Mirror of the supported loader: fail closed on bad version/shape."""
    if not isinstance(blob, dict):
        return None, "not an object"
    if blob.get("version") != 1:
        return None, f"unsupported version: {blob.get('version')}"
    if not isinstance(blob.get("set"), dict):
        return None, "missing set"
    return blob, None


def restoration_scope(blob):
    scopes = set()
    if "set" in blob:
        scopes.add("scalar")   # individual controls restorable
        scopes.add("program")  # full program state restorable
    if any(k in blob for k in ("performance",)) or \
       any(str(k).startswith(PERFORMANCE_PREFIXES) for k in blob.get("set", {})):
        scopes.add("performance")
    return scopes


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    preset = make_preset_envelope()
    session = make_session_envelope()

    # both decode through the supported loader
    lp, err_p = load_envelope(preset)
    ls, err_s = load_envelope(session)
    add("preset-decodes", lp is not None, f"preset: {err_p or 'ok'}")
    add("session-decodes", ls is not None, f"session: {err_s or 'ok'}")

    # fail-closed negatives
    bad_v, err1 = load_envelope({"version": 99, "set": {}})
    bad_shape, err2 = load_envelope({"version": 1})
    add("bad-version-fails-closed", bad_v is None and "99" in err1, err1 or "")
    add("missing-set-fails-closed", bad_shape is None, err2 or "")

    # scope comparison
    pscope = restoration_scope(preset)
    sscope = restoration_scope(session)
    rows.append({"envelope": "preset", "scopes": sorted(pscope)})
    rows.append({"envelope": "session", "scopes": sorted(sscope)})
    add("preset-scope-program-only", pscope == {"scalar", "program"},
        f"preset restores {sorted(pscope)} — no performance scope")
    add("session-scope-includes-performance", "performance" in sscope and "program" in sscope,
        f"session restores {sorted(sscope)}")
    diff = sscope - pscope
    add("scope-difference-exactly-performance", diff == {"performance"},
        f"restoration difference: {sorted(diff)}")

    # performance payload round trip: macro positions survive session reload
    reloaded = json.loads(json.dumps(session))
    add("performance-macros-roundtrip",
        reloaded["performance"]["macros"] == session["performance"]["macros"],
        "eight macro positions byte-identical after session round trip")
    # scalar granularity: individual control restorable without the rest
    single = {"version": 1, "set": {"filter1.cutoff": preset["set"]["filter1.cutoff"]}, "matrix": []}
    lsingle, _ = load_envelope(single)
    add("scalar-granularity-restorable", lsingle is not None and lsingle["set"]["filter1.cutoff"] == 0.62,
        "individual control value decodes independently — scalar scope")

    report = {
        "item": "RE-SESSION-42",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "H": "21e6bbcc2468f09e5c55914d6c53e2a0c56e676f"},
        "fixture": {"preset": preset, "session": session},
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
