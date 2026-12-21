#!/usr/bin/env python3
"""RE-BEAT-114 — 32-step stdin against the documented beat contract,
through the real rizzdaw-cli binary at pin 0b91a25b."""
import json
import struct
import subprocess
import sys

CLI = "/tmp/pinP/target/debug/rizzdaw-cli"


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    import os
    for f in ["/tmp/beat32-check.wav", "/tmp/beat-bad.wav"]:
        if os.path.exists(f):
            os.remove(f)
    r = subprocess.run(
        [CLI, "beat", "-", "/tmp/beat32-check.wav", "--bpm", "120"],
        stdin=open("/tmp/beat32.rack.json", "rb"),
        capture_output=True,
    )
    reply = json.loads(r.stdout)
    add("stdin-32-accepted", reply.get("ok") is True,
        f"32-step v2 rack on stdin accepted: ok={reply.get('ok')}")

    # echo preserves exact wire content (original wire values)
    rack = reply.get("rack", {})
    src = json.load(open("/tmp/beat32.rack.json"))
    kick_echo = [p for p in rack.get("pads", []) if p["sound"] == "kick"]
    kick_src = [p for p in src["pads"] if p["sound"] == "kick"]
    add("echo-preserves-wire-exactly",
        kick_echo and kick_echo[0]["steps"] == kick_src[0]["steps"] and kick_echo[0]["extra"] == kick_src[0]["extra"],
        "steps+extra echoed byte-exact")

    # duration contract: 32 steps = 2 bars of 16ths at 120bpm = 4.0s exactly
    add("duration-contract", reply.get("duration_seconds") == 4.0 and reply.get("frames") == 192000,
        f"duration {reply.get('duration_seconds')}s frames {reply.get('frames')} at 48k")

    # wav shape: RIFF/WAVE, stereo, non-silent (extensible fmt reads raw)
    blob = open("/tmp/beat32-check.wav", "rb").read()
    riff = blob[:4] == b"RIFF" and blob[8:12] == b"WAVE"
    ch = struct.unpack("<H", blob[22:24])[0]
    bits = struct.unpack("<H", blob[34:36])[0]
    rate = struct.unpack("<I", blob[24:28])[0]
    add("wav-shape", riff and ch == 2 and rate == 48000,
        f"riff={riff} ch={ch} rate={rate} bits={bits}")
    nonzero = any(b != 0 for b in blob[200:20000])
    add("non-silent-output", nonzero,
        "output carries rendered audio, not silence")

    # negative: 3 pads rejected per contract (4-16 required)
    bad = dict(src)
    bad["pads"] = src["pads"][:3]
    r2 = subprocess.run([CLI, "beat", "-", "/tmp/beat-bad.wav"], input=json.dumps(bad).encode(), capture_output=True)
    reply2 = json.loads(r2.stdout)
    add("contract-floor-enforced", reply2.get("ok") is False and "4–16" in reply2.get("error", {}).get("message", ""),
        "3-pad rack rejected with the documented 4–16 contract")

    report = {
        "item": "RE-BEAT-114",
        "pin": "0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f",
        "consumer": "real rizzdaw-cli beat stdin",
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
