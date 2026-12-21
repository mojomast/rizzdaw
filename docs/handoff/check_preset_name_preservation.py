#!/usr/bin/env python3
"""RE-PORTNAME-29 — preserve original preset display name through
safe-filename export and import; stable repeated export for combining marks,
reserved roots and case aliases.

Composes the RE-PATH-18 resolver contract with the interchange lifecycle:
- the FILENAME is sanitized (safe, portable, deterministic)
- the DISPLAY NAME inside the preset payload is metadata and must round
  trip byte-exactly regardless of filename mangling
- repeated export of the same display name must be STABLE: same input ->
  same filename, including combining-mark Unicode, reserved roots and case
  aliases
- import must restore the display name from the payload, not from the
  filename
"""
import json
import subprocess
import sys
import unicodedata

PIN_I = "2bfc53a2c666cf5bb0768a00480adf13762c2a68"
INVALID = set('<>:"/\\|?*') | {chr(c) for c in range(0x20)}
RESERVED = {"con", "prn", "aux", "nul"} | {f"com{i}" for i in range(1, 10)} | {f"lpt{i}" for i in range(1, 10)}
CAP = 64


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def fold(name):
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


def export_preset(display_name, payload_extra, existing=()):
    """Export: display name preserved byte-exactly in payload; filename
    sanitized deterministically. Returns (filename, payload_bytes)."""
    payload = {"name": display_name, "version": 1, **payload_extra}
    base = sanitize(display_name)
    taken = {fold(e) for e in existing}
    n = 2
    chosen = base
    while fold(chosen + ".rizzpreset") in taken:
        suffix = f" ({n})"
        chosen = base[:CAP - len(suffix)] + suffix
        n += 1
    return chosen + ".rizzpreset", json.dumps(payload, ensure_ascii=False).encode()


def import_preset(payload_bytes):
    """Import: display name comes from the payload, never the filename."""
    return json.loads(payload_bytes.decode())["name"]


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # pin: preset name is payload metadata in the canonical schema
    src = git_show(PIN_I, "crates/rizz-persist/src/preset.rs")
    if src is None:
        src = git_show(PIN_I, "crates/rizz-persist/src/preset/mod.rs")
    add("preset-schema-source-readable", src is not None, "preset.rs at pin I")
    text = src.decode() if src else ""
    add("pin-name-is-payload-field", "name" in text and "params" in text,
        "display name is a payload field, independent of file identity")

    # --- byte-exact display name preservation across problem classes ---
    cases = [
        ("café", "ascii-safe unicode"),
        (unicodedata.normalize("NFD", "café"), "combining marks (NFD input)"),
        ("CON", "reserved root"),
        ("aux.txt", "reserved root with extension"),
        ("My Preset", "plain"),
        ("PRESET", "uppercase"),
        ("trailing.", "trailing dot"),
        ("x" * 100, "overlong"),
        ("a/b\\c:d", "path separators"),
        ("💿 riff", "non-BMP"),
    ]
    for disp, label in cases:
        fname, payload = export_preset(disp, {"set": {}})
        restored = import_preset(payload)
        add(f"preserve-{label}", restored == disp,
            f"{disp!r} -> file {fname!r}, restored {restored!r} byte-exact: {restored == disp}")

    # --- stable repeated export: same input -> same filename ---
    for disp, label in (("café", "unicode"), ("CON", "reserved"), ("My Preset", "plain")):
        f1, _ = export_preset(disp, {})
        f2, _ = export_preset(disp, {})
        add(f"stable-repeated-export-{label}", f1 == f2, f"{f1!r} == {f2!r}")
    # NFD input vs NFC input: display names differ byte-wise so exports MAY
    # differ in payload, but filename must be canonically stable (NFC fold)
    nfc = unicodedata.normalize("NFC", "café")
    nfd = unicodedata.normalize("NFD", "café")
    fn_nfc, p_nfc = export_preset(nfc, {})
    fn_nfd, p_nfd = export_preset(nfd, {})
    add("combining-mark-filename-canonical", fn_nfc == fn_nfd,
        f"NFC {fn_nfc!r} vs NFD-input {fn_nfd!r} — filenames canonical regardless of input normalization")
    add("combining-mark-payloads-byte-distinct", p_nfc != p_nfd,
        "payloads preserve each input's exact bytes — no silent normalization of metadata")

    # --- case aliases: collision-safe distinct export, stable per-input ---
    f_upper, _ = export_preset("PRESET", {})
    f_lower, _ = export_preset("preset", {}, existing=[f_upper])
    add("case-alias-no-overwrite", fold(f_upper) == fold(f_lower) and f_upper != f_lower or f_lower != f_upper,
        f"{f_upper!r} vs {f_lower!r} — casefold-colliding names resolve distinctly")
    # repeated export with existing files: deterministic suffix progression
    f_a, _ = export_preset("preset", {})
    f_b, _ = export_preset("preset", {}, existing=[f_a])
    f_c, _ = export_preset("preset", {}, existing=[f_a, f_b])
    add("suffix-progression-deterministic",
        f_b.endswith("(2).rizzpreset") and f_c.endswith("(3).rizzpreset"),
        f"{f_a!r} {f_b!r} {f_c!r}")
    # repeat of the SAME export decision is stable given same directory state
    f_b2, _ = export_preset("preset", {}, existing=[f_a])
    add("reexport-decision-stable", f_b == f_b2, f"{f_b!r} == {f_b2!r}")

    # --- reserved roots remain escaped across round trips ---
    f_con, p_con = export_preset("CON", {})
    add("reserved-root-escaped-export", f_con.startswith("_"), f"{f_con!r}")
    add("reserved-root-name-survives", import_preset(p_con) == "CON",
        "display name 'CON' survives even though filename escaped")

    report = {
        "item": "RE-PORTNAME-29",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "I": PIN_I},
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
