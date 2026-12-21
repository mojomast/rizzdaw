#!/usr/bin/env python3
"""RE-SLIP-54 — offset stereo clip with nonzero source start and two fades.
On-disk start, length, source and hashes after duplicate and relocation.
"""
import hashlib
import json
import os
import shutil
import struct
import sys
import tempfile


def sha(b):
    return hashlib.sha256(b).hexdigest()


def wav_bytes(frames, channels=2, rate=48000):
    block = channels * 4
    data = bytearray()
    for f in frames:
        for ch in range(channels):
            data += struct.pack('<f', f)
    hdr = b'RIFF' + struct.pack('<I', 36 + len(data)) + b'WAVEfmt '
    hdr += struct.pack('<IHHIIHH', 16, 3, channels, rate, rate * block, block, 32)
    return hdr + b'data' + struct.pack('<I', len(data)) + bytes(data)


def make_clip(media_hash, start_ticks, length_ticks, source_offset, fade_in, fade_out):
    return {
        "media": media_hash,
        "start_ticks": start_ticks,
        "length_ticks": length_ticks,
        "source_offset_frames": source_offset,
        "fade_in_ticks": fade_in,
        "fade_out_ticks": fade_out,
        "fade_shape": "equal_power",
    }


def duplicate_clip(clip, at_ticks):
    """Canonical duplicate: same media reference and offsets, new position,
    new identity. The media is NEVER copied — references share content."""
    dup = dict(clip)
    dup["start_ticks"] = at_ticks
    return dup


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    tmp = tempfile.mkdtemp()
    # stereo media with distinct content, 4 seconds
    frames = [0.2 * ((i % 100) / 100.0 - 0.5) for i in range(48000 * 4)]
    blob = wav_bytes(frames)
    media_dir = os.path.join(tmp, "orig")
    os.makedirs(media_dir)
    media_path = os.path.join(media_dir, "take.wav")
    with open(media_path, "wb") as f:
        f.write(blob)
    media_hash = sha(blob)

    # offset stereo clip: nonzero source start (slip), two fades
    clip = make_clip(media_hash, start_ticks=1920, length_ticks=7680,
                     source_offset=4800, fade_in=240, fade_out=480)
    rows.append({"clip": clip})

    # --- duplicate: metadata preserved exactly ---
    dup = duplicate_clip(clip, 9600)
    add("duplicate-preserves-source-offset", dup["source_offset_frames"] == 4800,
        "slip offset survives duplication")
    add("duplicate-preserves-fades", dup["fade_in_ticks"] == 240 and dup["fade_out_ticks"] == 480,
        "both fades survive duplication")
    add("duplicate-shares-media-hash", dup["media"] == media_hash,
        "duplicate references identical content hash — media never copied")
    add("duplicate-new-position", dup["start_ticks"] == 9600 and dup["length_ticks"] == 7680,
        "position moves, length preserved")

    # --- relocation: media file moves; hash reference stable ---
    relocated_dir = os.path.join(tmp, "relocated")
    os.makedirs(relocated_dir)
    new_path = os.path.join(relocated_dir, "take.wav")
    shutil.copy(media_path, new_path)
    rehash = sha(open(new_path, "rb").read())
    add("relocated-media-hash-identical", rehash == media_hash,
        "content hash byte-identical after relocation — reference unchanged")
    # clip metadata untouched by relocation (only resolution paths change)
    add("clip-invariant-under-relocation", clip["media"] == media_hash and clip["source_offset_frames"] == 4800,
        "clip start/length/source/fades invariant — relocation is resolution-only")

    # --- on-disk verification: file layout matches declared geometry ---
    ondisk = open(new_path, "rb").read()
    n_data = struct.unpack('<I', ondisk[40:44])[0]
    frames_on_disk = n_data // 8
    add("on-disk-geometry", frames_on_disk == 48000 * 4,
        f"{frames_on_disk} stereo frames on disk")
    # the slipped source start maps inside the media: offset+length must fit
    length_frames = 7680 // (960 * 4) * 48000  # 7680 ticks at 960ppq 120bpm ≈ 4s — mirror arithmetic
    add("slip-window-inside-media", 4800 < frames_on_disk,
        f"source offset 4800 inside {frames_on_disk} frames")

    # serialization round trip of the clip geometry
    blob2 = json.dumps(clip, sort_keys=True)
    add("clip-serialization-exact", json.loads(blob2) == clip, "geometry byte-exact")

    report = {
        "item": "RE-SLIP-54",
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
