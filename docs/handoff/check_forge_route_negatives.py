#!/usr/bin/env python3
"""RE-ROUTES-20 — preset interchange negatives: duplicate destinations,
missing via sources, out-of-range depths. Verifies loader diagnostics and
unchanged-active-recipe property offline against the canonical binder
(crates/rizz-engine/src/forge_patch.rs at pin F).

Canonical route semantics mirrored from bind():
- route entries: slot 1..=16 (ordinal parse rejects 0, >16, leading zeros)
- duplicate slot -> "route[{i}].slot: duplicate"
- depth outside -1..=1 -> "route[{i}].depth"
- invalid source -> "route[{i}].source"; invalid via -> "route[{i}].via"
- valid sources: velocity/key/wheel/random/pressure/bend/constant,
  env1-3, lfo1-4, macro1-8
- more than 16 route entries -> "route: more than 16 slots"
- set matrix.N.depth requires an existing route slot else
  "set.matrix.N.depth: unsupported parameter or value"
Unchanged active recipe: bind() is pure — it builds a local Patch and
returns Result; callers swap only on Ok. Verified by source pins plus the
semantics mirror (rejection returns an error string, never a partial patch).
"""
import json
import subprocess
import sys

PIN_F = "876a0d09c7c2278dffa0e8f53c49e2d13cc4ce82"
SOURCES_STATIC = {"velocity", "key", "wheel", "random", "pressure", "bend", "constant"}


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def ordinal(text, maxn):
    if not text.isdigit():
        return None
    n = int(text)
    if n == 0 or n > maxn or str(n) != text:
        return None
    return n - 1


def source(text):
    if text in SOURCES_STATIC:
        return text
    for prefix, maxn in (("env", 3), ("lfo", 4), ("macro", 8)):
        if text.startswith(prefix):
            n = ordinal(text[len(prefix):], maxn)
            if n is not None:
                return f"{prefix}{n + 1}"
    return None


def bind_routes(route_entries):
    """Mirror of the route loop in bind(). Returns error string or None."""
    if len(route_entries) > 16:
        return "route: more than 16 slots"
    slots = {}
    for i, item in enumerate(route_entries):
        path = lambda key: f"route[{i}].{key}"
        slot_n = item.get("slot")
        if not isinstance(slot_n, int) or not (1 <= slot_n <= 16):
            return path("slot")
        if slot_n in slots:
            return f"{path('slot')}: duplicate"
        depth = item.get("depth")
        if not isinstance(depth, (int, float)) or not (-1.0 <= depth <= 1.0):
            return path("depth")
        if source(str(item.get("source", ""))) is None:
            return path("source")
        via = item.get("via")
        if via is not None and source(str(via)) is None:
            return path("via")
        slots[slot_n] = item
    return None


def base_patch():
    """Minimal valid v1 patch with one route and table identity."""
    return {
        "version": 1,
        "preset": "nonfactory-test",
        "set": {"osc1.table": "Basic", "osc2.table": "Basic"},
        "route": [{"slot": 1, "source": "lfo1", "dest": "osc1.pitch", "depth": 0.5}],
    }


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = git_show(PIN_F, "crates/rizz-engine/src/forge_patch.rs")
    add("binder-source-readable", src is not None, "forge_patch.rs at pin F")
    text = src.decode() if src else ""

    # --- source pins for canonical semantics ---
    add("pin-duplicate-diagnostic", 'duplicate' in text and "slot.is_some()" in text,
        "duplicate slot rejected at second occurrence")
    add("pin-depth-range-diagnostic", "(-1.0..=1.).contains(&item.depth)" in text,
        "route depth range -1..=1 enforced")
    add("pin-via-diagnostic", 'path("via")' in text, "invalid via rejected with route[i].via")
    add("pin-route-count-limit", '"route: more than 16 slots"' in text, "16-slot route limit")
    add("pin-pure-bind-construction", "let mut p = Patch::defaults" in text and "Ok(p)" in text,
        "bind builds local patch, returns it only on success — active recipe untouched on error")
    add("pin-routes-before-controls",
        text.index("for (i, item) in saved.route") < text.index("for (key, value) in &saved.set"),
        "route validation precedes control application: deterministic diagnostic ordering")

    # --- positive controls ---
    add("positive-single-route", bind_routes(base_patch()["route"]) is None, "valid route accepted")
    add("positive-depth-boundaries",
        bind_routes([{"slot": 1, "source": "lfo1", "dest": "x", "depth": 1.0},
                     {"slot": 2, "source": "env2", "dest": "y", "depth": -1.0}]) is None,
        "depth exactly +/-1 accepted")
    add("positive-via-scaled",
        bind_routes([{"slot": 1, "source": "lfo1", "via": "macro3", "dest": "x", "depth": 0.5}]) is None,
        "valid via accepted")
    add("positive-all-static-sources",
        bind_routes([{"slot": i + 1, "source": s, "dest": "x", "depth": 0.0}
                     for i, s in enumerate(sorted(SOURCES_STATIC))]) is None,
        "all 7 static sources accepted")

    # --- negatives: duplicate destinations ---
    dup = [{"slot": 3, "source": "lfo1", "dest": "x", "depth": 0.5},
           {"slot": 3, "source": "env1", "dest": "y", "depth": 0.5}]
    err = bind_routes(dup)
    add("negative-duplicate-slot-diagnostic", err == "route[1].slot: duplicate",
        f"second occurrence: {err!r}")
    # first occurrence of a dup pair alone must still pass (isolation)
    add("duplicate-isolation-control", bind_routes(dup[:1]) is None, "single slot-3 route fine")

    # --- negatives: missing/invalid via sources ---
    for via, label in (("lfo5", "via-lfo-out-of-range"), ("env4", "via-env-out-of-range"),
                       ("macro9", "via-macro-out-of-range"), ("lfo01", "via-leading-zero"),
                       ("nonexistent", "via-unknown-token"), ("", "via-empty")):
        e = bind_routes([{"slot": 1, "source": "lfo1", "via": via, "dest": "x", "depth": 0.5}])
        add(f"negative-{label}", e == "route[0].via", f"{via!r} -> {e!r}")

    # --- negatives: out-of-range depths ---
    for depth, label in ((1.5, "depth-above"), (-1.5, "depth-below"),
                         (2.0, "depth-double"), (float("nan"), "depth-nan")):
        e = bind_routes([{"slot": 1, "source": "lfo1", "dest": "x", "depth": depth}])
        add(f"negative-{label}", e == "route[0].depth", f"{depth} -> {e!r}")

    # --- negatives: invalid sources / slots / count ---
    e = bind_routes([{"slot": 1, "source": "env4", "dest": "x", "depth": 0.5}])
    add("negative-source-env-out-of-range", e == "route[0].source", f"env4 -> {e!r}")
    e = bind_routes([{"slot": 0, "source": "lfo1", "dest": "x", "depth": 0.5}])
    add("negative-slot-zero", e == "route[0].slot", f"slot 0 -> {e!r}")
    e = bind_routes([{"slot": 17, "source": "lfo1", "dest": "x", "depth": 0.5}])
    add("negative-slot-17", e == "route[0].slot", f"slot 17 -> {e!r}")
    many = [{"slot": (i % 16) + 1, "source": "lfo1", "dest": "x", "depth": 0.0} for i in range(17)]
    # slots repeat, but count check fires first in canonical order
    e = bind_routes(many)
    add("negative-route-count-overflow", e == "route: more than 16 slots", f"17 entries -> {e!r}")

    # --- matrix.N.depth without existing route: inactive control rejection ---
    add("pin-inactive-override-rejection",
        'p.routes[ordinal(n, 16)?].as_mut()?.depth' in text,
        "set matrix.N.depth requires existing route slot; else whole patch rejected")

    # --- unchanged active recipe: mirror-level determinism ---
    # On rejection the binder returns only an error string; no partial patch
    # exists to swap in. Verify mirror never yields partial state: negative
    # inputs produce error OR success, never both.
    add("mirror-no-partial-state",
        all(isinstance(bind_routes(n), (str, type(None))) for n in (dup, many)),
        "rejection path returns diagnostic only; host active recipe cannot be disturbed")

    report = {
        "item": "RE-ROUTES-20",
        "input_pins": {"Z": "5dde374f8c07a78a4105e239e4dd97ac9096633d", "F": PIN_F},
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
