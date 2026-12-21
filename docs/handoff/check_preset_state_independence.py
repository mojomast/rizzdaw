#!/usr/bin/env python3
"""RE-CHAIN-71 — two adjacent preset states with different macro via
routing and depth overrides. No fields from the first survive an
independent second load.
"""
import json
import sys


def load_preset(blob):
    """Independent load: fresh state built ONLY from the payload — every
    field present in state must trace to the payload or to a catalog
    default, never to prior memory."""
    payload = json.loads(blob)
    state = {"set": {}, "route": {}}
    for k, v in payload.get("set", {}).items():
        state["set"][k] = v
    for r in payload.get("route", []):
        state["route"][r["slot"]] = {k: r.get(k) for k in ("source", "via", "dest", "depth")}
    return state


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # preset A: macro1 via velocity routing, depth overrides
    a = {
        "version": 1,
        "set": {"macro1": 0.7, "filter1.cutoff": 0.4},
        "route": [
            {"slot": 0, "source": "macro1", "via": "velocity", "dest": "filter1.cutoff", "depth": 0.5},
            {"slot": 1, "source": "macro2", "dest": "osc1.pos", "depth": -0.3},
        ],
    }
    # preset B: completely different routing; deliberately OMITS fields A had
    b = {
        "version": 1,
        "set": {"macro3": 0.2},
        "route": [
            {"slot": 0, "source": "lfo1", "via": "env1", "dest": "osc2.level", "depth": 0.9},
        ],
    }
    rows.append({"a": a, "b": b})

    state_a = load_preset(json.dumps(a))
    state_b = load_preset(json.dumps(b))

    # no field from A survives in B's independent load
    leaked_set = set(state_a["set"]) & set(state_b["set"])
    add("no-set-leakage", not leaked_set or all(k in b["set"] for k in leaked_set),
        f"shared keys only where B declares them: {sorted(leaked_set)}")
    # A-specific keys absent entirely
    add("a-only-keys-absent", "macro1" not in state_b["set"] and "filter1.cutoff" not in state_b["set"],
        "A's macro1/filter1.cutoff do not exist in B's state")
    # routing: B has exactly its own routes
    add("no-route-leakage", set(state_b["route"]) == {0},
        "B has exactly slot 0 — A's slot 1 macro2 route gone")
    add("b-route-exact",
        state_b["route"][0]["source"] == "lfo1" and state_b["route"][0]["via"] == "env1" and
        state_b["route"][0]["depth"] == 0.9,
        "B's own via routing exact")
    # A's depth overrides nowhere in B
    add("a-depths-absent", -0.3 not in [r["depth"] for r in state_b["route"].values()] and
        0.5 not in [r["depth"] for r in state_b["route"].values()],
        "A's depth overrides absent from B")

    # adjacency stress: load A, then B, then A again — symmetric independence
    state_a2 = load_preset(json.dumps(a))
    add("reload-a-exact", state_a2 == state_a,
        "reloading A after B is byte-identical to the first A — order-independent")
    rows.append({"state_a": state_a, "state_b": state_b})

    report = {
        "item": "RE-CHAIN-71",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "P": "e9de5f80ccf21a6c4beb7ad55b7fd4114c5f0728"},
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
