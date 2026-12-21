#!/usr/bin/env python3
"""RE-TAIL-65 (fallback) — full-length stereo WAV with trailing digital
silence and odd-sized ancillary chunk. Truncated data detection, final
frame count preserved.
"""
import json
import struct
import sys


def build_wav(frames, channels=2, rate=48000, trailing_silence=0, odd_chunk=b""):
    block = channels * 4
    body = bytearray()
    for f in frames:
        for _ in range(channels):
            body += struct.pack("<f", f)
    body += struct.pack("<f", 0.0) * 0  # noop
    for _ in range(trailing_silence * channels):
        body += struct.pack("<f", 0.0)
    n = len(body)
    hdr = b"RIFF" + struct.pack("<I", 4 + (8 + 16) + (8 + len(odd_chunk) + (len(odd_chunk) % 2)) + (8 + n)) + b"WAVE"
    fmt = b"fmt " + struct.pack("<IHHIIHH", 16, 3, channels, rate, rate * block, block, 32)
    chunks = hdr + fmt
    if odd_chunk:
        pad = b"\x00" if len(odd_chunk) % 2 else b""
        chunks += b"LIST" + struct.pack("<I", len(odd_chunk)) + odd_chunk + pad
    return chunks + b"data" + struct.pack("<I", n) + bytes(body)


def parse_wav(blob):
    if len(blob) < 12 or blob[:4] != b"RIFF" or blob[8:12] != b"WAVE":
        return None, "not RIFF/WAVE"
    pos = 12
    fmt = None
    data = None
    while pos + 8 <= len(blob):
        cid = blob[pos:pos + 4]
        size = struct.unpack("<I", blob[pos + 4:pos + 8])[0]
        start = pos + 8
        end = start + size
        if end > len(blob):
            return None, f"truncated chunk {cid!r}: declares {size} bytes, file ends early"
        payload = blob[start:end]
        if cid == b"fmt ":
            fmt = struct.unpack("<HHIIHH", payload[:16])
        elif cid == b"data":
            data = payload
        pos = end + (size % 2)  # word-aligned padding
    if fmt is None or data is None:
        return None, "missing fmt or data"
    _, channels, rate, _, block, bits = fmt
    frames = len(data) // block
    if len(data) % block:
        return None, f"truncated data: {len(data)} bytes not a multiple of block {block}"
    return {"channels": channels, "rate": rate, "bits": bits, "frames": frames, "data": data}, None


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    tone = [0.1 * ((i % 50) / 50.0 - 0.5) for i in range(4800)]
    trailing = 1200  # frames of digital silence
    total_frames = len(tone) + trailing

    # odd-sized ancillary chunk: 7-byte LIST payload
    blob = build_wav(tone, trailing_silence=trailing, odd_chunk=b"ODDLY-7")
    parsed, err = parse_wav(blob)
    rows.append({"declared_frames": total_frames})
    add("odd-chunk-parses", parsed is not None, err or "ok")
    if parsed:
        add("final-frame-count-preserved", parsed["frames"] == total_frames,
            f"{parsed['frames']} == {total_frames} — trailing silence INCLUDED in frame count")
        # trailing silence actually zeros
        tail = parsed["data"][-8 * 2:]
        zeros = all(struct.unpack("<f", tail[i:i + 4])[0] == 0.0 for i in range(0, len(tail), 4))
        add("trailing-silence-is-digital-zero", zeros, "last frames exactly 0.0f")
        # full length: tone not clipped — first tone frame intact
        first = struct.unpack("<f", parsed["data"][:4])[0]
        add("leading-content-intact", abs(first - tone[0]) < 1e-9, f"first frame {first}")
    else:
        add("final-frame-count-preserved", False, "parse failed")
        add("trailing-silence-is-digital-zero", False, "parse failed")
        add("leading-content-intact", False, "parse failed")

    # truncated data: cut mid-data
    trunc = blob[:-100]
    p2, e2 = parse_wav(trunc)
    add("truncated-data-detected", p2 is None and e2 is not None and "truncat" in e2,
        e2 or "NOT DETECTED")
    # misaligned data (block not multiple) detected
    misaligned = build_wav(tone[:10])[:-3]  # shave bytes off the end within tolerance? craft directly:
    # craft data chunk with 5 extra bytes
    bad = bytearray(build_wav(tone[:10]))
    p3, e3 = parse_wav(bytes(bad[:-3]))
    add("misaligned-or-truncated-detected", p3 is None, e3 or "NOT DETECTED")

    report = {
        "item": "RE-TAIL-65",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "A": "790a4be3f1523a3abbb592c3f2eba4d774eb5b34"},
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
