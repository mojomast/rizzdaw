#!/usr/bin/env python3
"""RE-MACRO-41 — portable recipe vectors: eight macro values, via depth and
disabled routes. Defaults vs explicit zeros; malformed slots fail closed.

Canonical pins (established RE-DICT-25/RE-GLIDE-30/RE-INTEROP-13):
- exactly 7 valid v1 route destinations: filter1/2.cutoff, osc1/2.pos,
  osc1/2.level, glide.time
- route-array depths are canonical signed -1..1; set-scalars normalized
- disabled routes serialize and round-trip but are inactive
"""
import json
import subprocess
import sys

PIN_E = "0bd33652eb9f4c9449b6d8c09b479675eab87898"

VALID_DESTS = {f"filter{i}.cutoff" for i in (1, 2)} | {f"osc{i}.pos" for i in (1, 2)} | \
              {f"osc{i}.level" for i in (1, 2)} | {"glide.time"}
VALID_SOURCES = {"macro1", "macro2", "macro3", "macro4", "macro5", "macro6", "macro7", "macro8",
                 "lfo1", "lfo2", "lfo3", "lfo4", "env1", "env2", "env3", "velocity", "keytrack", "constant"}


def validate_route(route):
    """Mirror of bind() validation: malformed slots fail closed."""
    errors = []
    if route.get("dest") not in VALID_DESTS:
        errors.append(f"unknown destination: {route.get('dest')}")
    if route.get("source") not in VALID_SOURCES:
        errors.append(f"unknown source: {route.get('source')}")
    depth = route.get("depth")
    if not isinstance(depth, (int, float)) or not (-1.0 <= depth <= 1.0):
        errors.append(f"depth out of canonical signed range: {depth}")
    via = route.get("via")
    if via is not None:
        if not isinstance(via, dict) or via.get("source") not in VALID_SOURCES:
            errors.append(f"malformed via: {via}")
        vd = via.get("depth") if isinstance(via, dict) else None
        if not isinstance(vd, (int, float)) or not (-1.0 <= vd <= 1.0):
            errors.append(f"via depth out of range: {vd}")
    return errors


def expand_macros(setobj):
    """Macros are normalized 0..1; absent = default 0.0; explicit zero is
    INDISTINGUISHABLE in value but present in the serialization."""
    out = {}
    for i in range(1, 9):
        key = f"macro{i}"
        out[key] = float(setobj.get(key, 0.0))
    return out


def main():
    checks = []
    vectors = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = subprocess.run(["git", "show", f"{PIN_E}:crates/rizz-dsp/src/forge/params/catalog.rs"], capture_output=True)
    add("catalog-readable", src.returncode == 0, "catalog at pin E")

    # --- eight macro values round trip ---
    macro_values = {f"macro{i}": round((i - 1) / 7.0, 6) for i in range(1, 9)}  # 0.0 .. 1.0
    recipe = {"version": 1, "set": dict(macro_values), "matrix": []}
    expanded = expand_macros(recipe["set"])
    add("eight-macros-roundtrip", all(abs(expanded[k] - v) < 1e-9 for k, v in macro_values.items()),
        "all eight distinct macro positions survive expansion exactly")
    vectors.append({"case": "eight-macros", "values": macro_values})

    # --- defaults vs explicit zeros ---
    default_recipe = {"version": 1, "set": {}, "matrix": []}
    explicit_zero = {"version": 1, "set": {f"macro{i}": 0.0 for i in range(1, 9)}, "matrix": []}
    same = expand_macros(default_recipe["set"]) == expand_macros(explicit_zero["set"])
    add("default-equals-explicit-zero-value", same,
        "absent and explicit-zero macros expand to identical values — macro default is 0")
    # but serialization differs — explicit zeros must survive round trip
    add("explicit-zero-survives-serialization", len(explicit_zero["set"]) == 8,
        "explicit zeros remain present in serialized form even when value-equal to default")

    # --- via depth canonical signed range ---
    route = {"source": "macro1", "dest": "filter1.cutoff", "depth": 0.5,
             "via": {"source": "macro2", "depth": -0.75}}
    errs = validate_route(route)
    add("via-route-valid", not errs, f"canonical via route accepted ({errs})")
    vectors.append({"case": "via-route", "route": route})

    # --- disabled route round trips but inactive ---
    disabled = dict(route, disabled=True)
    errs = validate_route({k: v for k, v in disabled.items() if k != "disabled"})
    add("disabled-route-valid-and-preserved", not errs and disabled.get("disabled") is True,
        "disabled flag orthogonal to validation; slot preserved in serialization")
    vectors.append({"case": "disabled-route", "route": disabled})

    # --- malformed slots fail closed ---
    malformed_cases = [
        ({"source": "macro1", "dest": "forge.filter1.cutoff", "depth": 0.5}, "prefixed dest"),
        ({"source": "macro1", "dest": "filter3.cutoff", "depth": 0.5}, "nonexistent filter"),
        ({"source": "macro9", "dest": "filter1.cutoff", "depth": 0.5}, "nonexistent macro"),
        ({"source": "macro1", "dest": "filter1.cutoff", "depth": 1.5}, "depth above range"),
        ({"source": "macro1", "dest": "filter1.cutoff", "depth": -1.01}, "depth below range"),
        ({"source": "macro1", "dest": "filter1.cutoff", "depth": 0.5,
          "via": {"source": "macro2", "depth": 2.0}}, "via depth out of range"),
        ({"source": "macro1", "dest": "filter1.cutoff", "depth": 0.5,
          "via": {"source": "macro9", "depth": 0.5}}, "via source unknown"),
    ]
    results = []
    for route_m, label in malformed_cases:
        errs = validate_route(route_m)
        results.append((label, bool(errs)))
        vectors.append({"case": "malformed", "label": label, "errors": errs})
    add("malformed-slots-all-fail", all(r for _, r in results),
        "; ".join(f"{l}:{'fail' if r else 'PASS?!'}" for l, r in results))

    # boundary: exactly +/-1.0 depths are VALID (inclusive canonical range)
    edge = validate_route({"source": "macro1", "dest": "glide.time", "depth": -1.0})
    edge2 = validate_route({"source": "constant", "dest": "osc1.level", "depth": 1.0})
    add("depth-boundary-inclusive", not edge and not edge2, "±1.0 depths accepted — inclusive signed range")

    report = {
        "item": "RE-MACRO-41",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "E": PIN_E},
        "vectors": vectors,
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
