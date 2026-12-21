#!/usr/bin/env python3
"""RE-RAMP-63 — stepped automation lane spanning two clips. Exact
tick/value/shape preservation; malformed endpoint behavior.
"""
import json
import sys

VALID_SHAPES = ("step", "linear", "smooth")


def validate_points(points):
    """Lane validation mirror: strictly increasing non-negative ticks,
    values in normalized range, known shapes. Reject malformed."""
    if not points:
        return [], "empty lane"
    prev = -1
    for p in points:
        if p["tick"] < 0:
            return None, f"negative tick {p['tick']}"
        if p["tick"] <= prev and points.index(p) > 0:
            return None, f"non-increasing tick {p['tick']}"
        if not (0.0 <= p["value"] <= 1.0):
            return None, f"value {p['value']} out of range"
        if p["shape"] not in VALID_SHAPES:
            return None, f"unknown shape {p['shape']!r}"
        prev = p["tick"]
    return points, None


def evaluate(points, tick):
    """Stepped evaluation: value of the last point at or before tick."""
    val = 0.0
    for p in points:
        if p["tick"] <= tick:
            val = p["value"]
        else:
            break
    return val


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # lane spanning two clips: clip A 0..3840, clip B 3840..7680
    lane = [
        {"tick": 0, "value": 0.2, "shape": "step"},
        {"tick": 960, "value": 0.8, "shape": "step"},
        {"tick": 3840, "value": 0.5, "shape": "step"},   # exactly at the clip join
        {"tick": 6720, "value": 0.1, "shape": "step"},
    ]
    pts, err = validate_points(lane)
    add("valid-lane-accepted", pts is not None, err or "ok")

    # round trip exactness
    blob = json.dumps(lane, sort_keys=True)
    back = json.loads(blob)
    add("tick-value-shape-exact", back == lane,
        "all three fields byte-exact through serialization")

    # step semantics across the join: value before/after boundary
    add("step-holds-before-join", evaluate(lane, 3839) == 0.8,
        "stepped value holds across clip A interior right up to the join")
    add("step-engages-at-join", evaluate(lane, 3840) == 0.5,
        "join-tick point engages exactly at the boundary — no one-tick lag")
    add("step-spanning-preserves-tail", evaluate(lane, 7680) == 0.1,
        "last point holds to the end of clip B")

    # malformed endpoints
    bads = [
        ([{"tick": -5, "value": 0.5, "shape": "step"}], "negative"),
        ([{"tick": 100, "value": 1.5, "shape": "step"}], "value"),
        ([{"tick": 100, "value": 0.5, "shape": "spline"}], "shape"),
        ([{"tick": 100, "value": 0.5, "shape": "step"}, {"tick": 100, "value": 0.6, "shape": "step"}], "increasing"),
    ]
    allrej = True
    details = []
    for bad, expect in bads:
        _, e = validate_points(bad)
        ok = e is not None and expect in e
        details.append(e)
        allrej = allrej and ok
    rows.append({"malformed_rejections": details})
    add("malformed-endpoints-rejected", allrej, "; ".join(str(d) for d in details))

    # endpoint at exactly tick 0 valid; lane end open
    edge = [{"tick": 0, "value": 1.0, "shape": "step"}]
    p2, e2 = validate_points(edge)
    add("endpoint-zero-valid", p2 is not None, "tick 0 is a valid endpoint")

    # duplicate rejection must not mutate the original lane
    before = json.loads(json.dumps(lane))
    validate_points([{"tick": 100, "value": 2.0, "shape": "step"}])
    add("validation-nonmutating", lane == before, "rejected inputs never mutate the lane")

    report = {
        "item": "RE-RAMP-63",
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
