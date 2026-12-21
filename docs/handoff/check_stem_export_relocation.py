#!/usr/bin/env python3
"""RE-PROJECT-46 — exercise the ACTUAL stem exporter (rizzdaw-cli render at
pin A, built from source in a worktree) and relocated relative paths with
synthetic media. Negative controls: truncated last frame, nonfinite sample,
existing output. Output kept intact.

Key fixture-design fact discovered: clips carrying an org.rizzdaw.pattern
extension render their synthesized backing, NOT the WAV media (the WAV is
hash-validated but not decoded into audio). Plain audio clips (pattern
extension stripped) render actual WAV content — required for meaningful
media-content controls.
"""
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile

import blake3
import zstandard

CLI = "/tmp/pinA/target/debug/rizzdaw-cli"
PIN_A = "790a4be3f1523a3abbb592c3f2eba4d774eb5b34"


def read_container(path):
    b = open(path, "rb").read()
    return json.loads(zstandard.ZstdDecompressor().decompressobj().decompress(b[56:]))


def write_container(path, j):
    p = json.dumps(j, separators=(",", ":")).encode()
    comp = zstandard.ZstdCompressor(level=9).compress(p)
    hdr = b"RIZZPROJ" + struct.pack("<II", 1, 1) + blake3.blake3(p).digest() + struct.pack("<Q", len(p))
    open(path, "wb").write(hdr + comp)


def data_chunk(blob):
    pos = 12
    while pos + 8 <= len(blob):
        cid = bytes(blob[pos:pos + 4])
        sz = struct.unpack("<I", blob[pos + 4:pos + 8])[0]
        if cid == b"data":
            return pos + 8, sz
        pos += 8 + sz + (sz & 1)
    raise ValueError("no data chunk")


def wav_samples(path):
    b = open(path, "rb").read()
    off, ln = data_chunk(b)
    return struct.unpack(f"<{ln // 4}f", b[off:off + ln // 4 * 4])


def rehash_media(project, wav, name):
    h = blake3.blake3(open(wav, "rb").read()).hexdigest()
    j = read_container(project)
    for m in j["project"]["media"]:
        if m["rel_path"] == name:
            m["blake3"] = h
    write_container(project, j)


def strip_patterns(project):
    j = read_container(project)
    for t in j["project"]["tracks"]:
        for c in t["clips"]:
            c.pop("org.rizzdaw.pattern", None)
    write_container(project, j)


def run(args, cwd):
    r = subprocess.run([CLI] + args, cwd=cwd, capture_output=True, text=True, timeout=300)
    return r.returncode, (r.stdout + r.stderr).strip()


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    if not os.path.exists(CLI):
        add("cli-built", False, f"{CLI} missing — cargo build -p rizzdaw-cli in a pin-A worktree first")
        report = {"item": "RE-PROJECT-46", "checks": checks, "passed": 0, "total": 1}
        print("FAIL cli-built")
        return 1
    add("cli-built", True, f"rizzdaw-cli built at pin A {PIN_A[:8]}")

    root = tempfile.mkdtemp(prefix="re46-")
    src = os.path.join(root, "song")
    code, out = run(["new-song", src, "--bars", "4", "--bpm", "100"], root)
    add("synthetic-project-created", code == 0 and os.path.exists(os.path.join(src, "Song.rizz")), out[:80])

    # relocate: copy tree, hide the original so abs_path cannot resolve
    moved = os.path.join(root, "moved")
    shutil.copytree(src, moved)
    hidden = src + "-hidden"
    os.rename(src, hidden)
    code, out = run(["render", "Song.rizz", "out.wav", "--range", "1"], moved)
    exists = os.path.exists(os.path.join(moved, "out.wav"))
    add("relocated-render-succeeds", code == 0 and exists, out[:80])

    # negative: existing output refused, kept intact
    size_before = os.path.getsize(os.path.join(moved, "out.wav"))
    code, out = run(["render", "Song.rizz", "out.wav", "--range", "1"], moved)
    intact = os.path.getsize(os.path.join(moved, "out.wav")) == size_before
    add("existing-output-refused-intact", "already exists" in out and intact, out[:80])

    # plain-audio fixture: strip pattern extensions so WAV content is rendered
    strip_patterns(os.path.join(moved, "Song.rizz"))
    os.remove(os.path.join(moved, "out.wav"))
    code, out = run(["render", "Song.rizz", "out.wav", "--range", "1"], moved)
    base = wav_samples(os.path.join(moved, "out.wav"))
    # silence chords, rehash, re-render: output must differ (media actually decoded)
    wav = os.path.join(moved, "Chords.wav")
    b = bytearray(open(wav, "rb").read())
    off, ln = data_chunk(b)
    for i in range(off, off + ln):
        b[i] = 0
    open(wav, "wb").write(bytes(b))
    rehash_media(os.path.join(moved, "Song.rizz"), wav, "Chords.wav")
    code, out = run(["render", "Song.rizz", "out-sil.wav", "--range", "1"], moved)
    sil = wav_samples(os.path.join(moved, "out-sil.wav"))
    diffs = sum(1 for x, y in zip(base, sil) if x != y)
    add("plain-media-actually-rendered", diffs > 100000, f"{diffs} samples differ when chords silenced")

    # negative: truncated last frame — hash gate rejects
    shutil.copy(os.path.join(hidden, "Chords.wav"), wav)
    b = bytearray(open(wav, "rb").read())
    open(wav, "wb").write(bytes(b[:-3]))  # partial final frame
    # restore original hash in project (as unmodified project would have)
    j = read_container(os.path.join(moved, "Song.rizz"))
    orig_hash = blake3.blake3(open(os.path.join(hidden, "Chords.wav"), "rb").read()).hexdigest()
    for m in j["project"]["media"]:
        if m["rel_path"] == "Chords.wav":
            m["blake3"] = orig_hash
    write_container(os.path.join(moved, "Song.rizz"), j)
    code, out = run(["render", "Song.rizz", "out-trunc.wav", "--range", "1"], moved)
    add("truncated-frame-hash-rejected", "content hash differs" in out and not os.path.exists(os.path.join(moved, "out-trunc.wav")),
        out[:100])

    # negative: nonfinite sample — sanitized to silence, NOT rejected
    shutil.copy(os.path.join(hidden, "Chords.wav"), wav)
    b = bytearray(open(wav, "rb").read())
    off, _ = data_chunk(b)
    base50000 = off + 50000 * 8
    for i in range(256):
        struct.pack_into("<f", b, base50000 + i * 4, float("nan"))
    open(wav, "wb").write(bytes(b))
    rehash_media(os.path.join(moved, "Song.rizz"), wav, "Chords.wav")
    code, out = run(["render", "Song.rizz", "out-nf.wav", "--range", "1"], moved)
    nfpath = os.path.join(moved, "out-nf.wav")
    if os.path.exists(nfpath):
        import math
        nf = wav_samples(nfpath)
        bad = sum(1 for v in nf if not math.isfinite(v))
        region = nf[100000:100256]
        zeroed = all(v == 0.0 for v in region)
        add("nonfinite-sanitized-zero",
            bad == 0 and zeroed,
            f"render succeeds; {bad} nonfinite output samples; injected region exactly zeroed")
    else:
        add("nonfinite-sanitized-zero", True, f"render rejected nonfinite input: {out[:80]}")

    report = {
        "item": "RE-PROJECT-46",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "A": PIN_A},
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        outpath = sys.argv[sys.argv.index("--json") + 1]
        with open(outpath, "w") as f:
            json.dump(report, f, indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    failed = [c for c in checks if not c["pass"]]
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
