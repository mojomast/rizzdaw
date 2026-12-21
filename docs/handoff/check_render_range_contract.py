#!/usr/bin/env python3
"""RE-RANGE-111 — machine-checkable render range/destination evidence."""
import json
import os
import struct
import subprocess
import sys

CLI = "/tmp/pinP/target/debug/rizzdaw-cli"
D = "/tmp/range111-check"


def render(project, out, extra):
    r = subprocess.run([CLI, "render", project, out] + extra, capture_output=True, text=True)
    return r


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    os.makedirs(D, exist_ok=True)
    if not os.path.exists(f"{D}/song/Song.rizz"):
        subprocess.run([CLI, "new-song", f"{D}/song", "--bars", "4", "--bpm", "120"], capture_output=True)
    proj = f"{D}/song/Song.rizz"
    for f in ["full.wav", "r2.wav", "r24.wav"]:
        try:
            os.remove(f"{D}/{f}")
        except FileNotFoundError:
            pass

    r = render(proj, f"{D}/full.wav", [])
    add("full-render", "384000 frames" in r.stdout, f"4 bars at 120bpm = 384000 frames — {r.stdout.strip()[-60:]}")
    r = render(proj, f"{D}/r2.wav", ["--range", "2"])
    add("range-is-length-in-bars", "192000 frames" in r.stdout,
        "--range 2 renders exactly 2 bars (192000 frames)")
    size2 = os.path.getsize(f"{D}/r2.wav")
    add("float32-byte-exact", size2 == 192000 * 4 * 2 + 68,
        f"stereo float32 size {size2} == frames*8+68")

    # clobber refusal
    before = open(f"{D}/r2.wav", "rb").read()
    r = render(proj, f"{D}/r2.wav", ["--range", "2"])
    add("destination-never-overwritten",
        "already exists" in (r.stdout + r.stderr) and open(f"{D}/r2.wav", "rb").read() == before,
        "second render refused, original bytes untouched")

    r = render(proj, f"{D}/r24.wav", ["--range", "1", "--pcm24"])
    size24 = os.path.getsize(f"{D}/r24.wav")
    add("pcm24-shape", "96000 frames" in r.stdout and size24 == 96000 * 3 * 2 + 68,
        f"24-bit size {size24} == frames*6+68")

    report = {
        "item": "RE-RANGE-111",
        "pin": "0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f",
        "consumer": "real rizzdaw-cli render",
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        json.dump(report, open(sys.argv[sys.argv.index("--json") + 1], "w"), indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 0 if all(c["pass"] for c in checks) else 1


if __name__ == "__main__":
    sys.exit(main())
