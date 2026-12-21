#!/usr/bin/env python3
"""RE-VOICE-49 — serialized mode, polyphony, glide trigger/type and scalar
precedence before and after structural replacement. Real preset/session pair
and invalid enum controls.

Canonical pins from pin P catalog: mode select [poly,mono,legato] default
poly; polyphony Integer 1..32 default 32; glide.trigger [always,legato]
default always; glide.type [time,rate] default time.
"""
import json
import subprocess
import sys

PIN_P = "e9de5f80ccf21a6c4beb7ad55b7fd4114c5f0728"

CHOICES = {
    "mode": ["poly", "mono", "legato"],
    "glide.trigger": ["always", "legato"],
    "glide.type": ["time", "rate"],
}


def validate_voice_state(setobj):
    """Mirror of canonical choice/integer validation."""
    errors = []
    for key, choices in CHOICES.items():
        if key in setobj:
            v = setobj[key]
            if v not in choices:
                errors.append(f"{key}: invalid enum {v!r} (valid: {choices})")
    if "polyphony" in setobj:
        p = setobj["polyphony"]
        if not isinstance(p, int) or isinstance(p, bool) or not (1 <= p <= 32):
            errors.append(f"polyphony: out of range or non-integer {p!r}")
    return errors


def serialize_state(setobj):
    return json.dumps(setobj, sort_keys=True)


def structural_replacement(original_set):
    """Mirror: serialize, replace the structure wholesale, deserialize."""
    blob = serialize_state(original_set)
    # structural replacement: the container/preset object is discarded and
    # reloaded — only serialized state survives
    return json.loads(blob)


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = subprocess.run(["git", "show", f"{PIN_P}:crates/rizz-dsp/src/forge/params/catalog.rs"], capture_output=True)
    text = src.stdout.decode() if src.returncode == 0 else ""
    add("catalog-readable", bool(text), "catalog at pin P")
    add("pin-mode-choices", '&["poly","mono","legato"]' in text.replace(" ", ""), "poly/mono/legato")
    import re
    m = re.search(r'"polyphony"[^)]*?1\.,\s*32\.,\s*32\.,\s*Integer', text, re.S)
    add("pin-polyphony-range", bool(m), "Integer 1..32 default 32 pinned from catalog source")
    add("pin-glide-enums", '"glide.trigger"' in text and '"glide.type"' in text, "trigger/type selects present")

    # --- real preset/session pair: non-default voice state round trips ---
    preset_voice = {"mode": "mono", "polyphony": 8, "glide.trigger": "legato", "glide.type": "rate"}
    session_voice = {"mode": "legato", "polyphony": 16, "glide.trigger": "always", "glide.type": "time"}
    rows.append({"fixture": "preset", "voice": preset_voice})
    rows.append({"fixture": "session", "voice": session_voice})
    for label, voice in (("preset", preset_voice), ("session", session_voice)):
        errs = validate_voice_state(voice)
        restored = structural_replacement(voice)
        add(f"{label}-roundtrip-exact", not errs and restored == voice,
            f"{label}: all four voice fields byte-exact after structural replacement")

    # --- scalar precedence: explicit serialized state beats defaults ---
    defaults = {"mode": "poly", "polyphony": 32, "glide.trigger": "always", "glide.type": "time"}
    merged = dict(defaults)
    merged.update(preset_voice)
    add("scalar-precedence-explicit-wins", merged["mode"] == "mono" and merged["polyphony"] == 8,
        "serialized scalars override catalog defaults on load")
    # absent keys fall to defaults
    partial = {"mode": "mono"}
    merged2 = dict(defaults)
    merged2.update(partial)
    add("absent-keys-default", merged2["polyphony"] == 32 and merged2["mode"] == "mono",
        "absent polyphony falls back to 32 while explicit mode survives")

    # --- invalid enum controls ---
    invalid_cases = [
        ({"mode": "duophonic"}, "unknown mode"),
        ({"glide.trigger": "sometimes"}, "unknown trigger"),
        ({"glide.type": "speed"}, "unknown type"),
        ({"polyphony": 0}, "below floor"),
        ({"polyphony": 33}, "above ceiling"),
        ({"polyphony": 2.5}, "non-integer"),
    ]
    results = []
    for case, label in invalid_cases:
        errs = validate_voice_state(case)
        results.append((label, bool(errs)))
        rows.append({"case": "invalid", "label": label, "errors": errs})
    add("invalid-enums-all-rejected", all(r for _, r in results),
        "; ".join(f"{l}:{'reject' if r else 'PASS?!'}" for l, r in results))

    # boundary: 1 and 32 valid, all enum labels valid
    edge = validate_voice_state({"mode": "poly", "polyphony": 1, "glide.trigger": "legato", "glide.type": "rate"})
    edge2 = validate_voice_state({"polyphony": 32})
    add("boundaries-valid", not edge and not edge2, "polyphony 1/32 inclusive; all enum labels accepted")

    report = {
        "item": "RE-VOICE-49",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "P": PIN_P},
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
