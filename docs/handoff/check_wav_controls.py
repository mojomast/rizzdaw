#!/usr/bin/env python3
"""RE-WAV-38 — disposable PCM24/float WAV duration and channel-order
controls. Rejects short data, frame alignment errors and nonfinite audio.
"""
import json
import math
import struct
import sys


def build_wav(fmt, channels, rate, frames_data, bits):
    """frames_data: list of frames, each a list of channel values.
    fmt 3 = float32, fmt 1 = PCM (bits 24)."""
    block = channels * (bits // 8)
    data = bytearray()
    for frame in frames_data:
        for ch in range(channels):
            v = frame[ch]
            if fmt == 3:
                data += struct.pack('<f', v)
            else:  # pcm24
                iv = int(max(-1.0, min(1.0, v)) * 8388607)
                if iv < 0:
                    iv += 1 << 24
                data += bytes((iv & 0xFF, (iv >> 8) & 0xFF, (iv >> 16) & 0xFF))
    hdr = b'RIFF' + struct.pack('<I', 36 + len(data)) + b'WAVEfmt '
    hdr += struct.pack('<IHHIIHH', 16, fmt, channels, rate, rate * block, block, bits)
    return bytearray(hdr + b'data' + struct.pack('<I', len(data)) + bytes(data))


def parse_wav(blob):
    """Strict parser: returns (info, error)."""
    if len(blob) < 44 or blob[:4] != b'RIFF' or blob[8:12] != b'WAVE':
        return None, "not a WAV"
    fmt, channels, rate, block, bits = struct.unpack('<HHH', blob[20:26])[0], struct.unpack('<H', blob[22:24])[0], struct.unpack('<I', blob[24:28])[0], struct.unpack('<H', blob[32:34])[0], struct.unpack('<H', blob[34:36])[0]
    data_size = struct.unpack('<I', blob[40:44])[0]
    frame_bytes = channels * (bits // 8)
    if block != frame_bytes:
        return None, f"block align {block} != {frame_bytes}"
    if len(blob) - 44 < data_size:
        return None, "short data"
    if data_size % frame_bytes != 0:
        return None, "frame alignment error"
    nframes = data_size // frame_bytes
    frames = []
    raw = bytes(blob[44:44 + data_size])
    for i in range(nframes):
        frame = []
        for ch in range(channels):
            off = i * frame_bytes + ch * (bits // 8)
            if fmt == 3:
                v = struct.unpack('<f', raw[off:off + 4])[0]
            else:
                b = raw[off:off + 3]
                iv = b[0] | (b[1] << 8) | (b[2] << 16)
                if iv & 0x800000:
                    iv -= 1 << 24
                v = iv / 8388608.0
            if not math.isfinite(v):
                return None, "nonfinite audio"
            frame.append(v)
        frames.append(frame)
    return {"fmt": fmt, "channels": channels, "rate": rate, "frames": frames,
            "duration": nframes / rate}, None


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    rate = 48000
    # stereo fixture with DISTINCT channel content (channel-order control)
    frames = [[0.5 * math.sin(i / 10.0), 0.25 * math.cos(i / 10.0)] for i in range(480)]  # 10ms

    # float32 round trip
    wf = build_wav(3, 2, rate, frames, 32)
    info, err = parse_wav(wf)
    add("float-parses", info is not None, err or f"{info['channels']}ch {len(info['frames'])} frames")
    add("float-duration-exact", abs(info["duration"] - 480 / rate) < 1e-12, f"{info['duration']*1000:.3f} ms")
    add("float-channel-order-preserved",
        abs(info["frames"][5][0] - frames[5][0]) < 1e-7 and abs(info["frames"][5][1] - frames[5][1]) < 1e-7,
        "L/R distinct content returns in original order")

    # pcm24 round trip
    wp = build_wav(1, 2, rate, frames, 24)
    info24, err = parse_wav(wp)
    add("pcm24-parses", info24 is not None, err or "ok")
    err24 = max(abs(a - b) for fa, fb in zip(info24["frames"], frames) for a, b in zip(fa, fb))
    add("pcm24-quantization-bounded", err24 < 2 / 8388608.0, f"max error {err24:.3e} within 2 lsb")
    add("pcm24-channel-order-preserved",
        abs(info24["frames"][5][0] - frames[5][0]) < 1e-6 and abs(info24["frames"][5][1] - frames[5][1]) < 1e-6,
        "channel order intact through 24-bit quantization")

    # short data: truncate payload
    short = wf[:-10]
    # fix RIFF size mismatch is fine — parser must reject on short data
    _, err = parse_wav(short)
    add("short-data-rejected", err == "short data", err or "NOT REJECTED")

    # frame alignment error: data size not divisible by frame bytes
    bad = bytearray(wf)
    struct.pack_into('<I', bad, 40, struct.unpack('<I', bad[40:44])[0] - 2)  # odd size
    _, err = parse_wav(bad)
    add("frame-alignment-rejected", err == "frame alignment error", err or "NOT REJECTED")

    # nonfinite audio
    nf_frames = [[float('nan'), 0.0]] + [[0.0, 0.0]] * 10
    wn = build_wav(3, 2, rate, nf_frames, 32)
    _, err = parse_wav(wn)
    add("nonfinite-rejected", err == "nonfinite audio", err or "NOT REJECTED")
    inf_frames = [[float('inf'), 0.0]] + [[0.0, 0.0]] * 10
    wi = build_wav(3, 2, rate, inf_frames, 32)
    _, err = parse_wav(wi)
    add("infinite-rejected", err == "nonfinite audio", err or "NOT REJECTED")

    report = {
        "item": "RE-WAV-38",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a"},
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
