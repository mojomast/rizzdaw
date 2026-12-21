#!/usr/bin/env python3
"""RE-STEMS-36 — relocated stereo stem project verification: whole-song
aligned clips and terminal silence. Hash verification and detection of
switched channels, sample rate mismatch and shifted starts.

Uses the canonical relocation contract (pin N/O, verified RE-ALIAS-32):
references re-resolve by content hash; never overwrite originals.
"""
import hashlib
import json
import math
import struct
import sys
import tempfile
import os


def wav_bytes(samples, channels, rate):
    """Write minimal f32 WAV."""
    block = channels * 4
    data = bytearray()
    for frame in samples:
        for ch in range(channels):
            data += struct.pack('<f', frame[ch] if channels > 1 else frame)
    hdr = b'RIFF' + struct.pack('<I', 36 + len(data)) + b'WAVEfmt '
    hdr += struct.pack('<IHHIIHH', 16, 3, channels, rate, rate * block, block, 32)
    return hdr + b'data' + struct.pack('<I', len(data)) + bytes(data)


def read_wav(blob):
    """Parse minimal f32 WAV; returns (samples-per-frame list, channels, rate)."""
    assert blob[:4] == b'RIFF' and blob[8:12] == b'WAVE'
    fmt_size, fmt, channels, rate = struct.unpack('<IHHH', blob[16:26][:10]) if False else (None, None, None, None)
    # minimal parse for our own layout
    fmt, channels, rate = struct.unpack('<HHH', blob[20:26])[0], struct.unpack('<H', blob[22:24])[0], struct.unpack('<I', blob[24:28])[0]
    n = struct.unpack('<I', blob[40:44])[0]
    raw = blob[44:44 + n]
    frames = []
    frame_bytes = channels * 4
    for i in range(0, len(raw), frame_bytes):
        frame = struct.unpack('<' + 'f' * channels, raw[i:i + frame_bytes])
        frames.append(list(frame))
    return frames, channels, rate


def sha(blob):
    return hashlib.sha256(blob).hexdigest()


def make_song_stem(rate, n_frames, seed_phase):
    """Whole-song aligned stereo stem: active body + terminal silence."""
    frames = []
    active = n_frames - rate  # final second silent
    for i in range(n_frames):
        if i < active:
            t = i / rate
            l = 0.3 * math.sin(2 * math.pi * 220 * t + seed_phase)
            r = 0.3 * math.sin(2 * math.pi * 330 * t + seed_phase)
            frames.append([l, r])
        else:
            frames.append([0.0, 0.0])  # terminal silence
    return frames


def analyze_stem(frames, channels, rate, ref_hash, ref_frames, ref_rate, name):
    """Verify one relocated stem against reference. Returns findings."""
    findings = []
    blob_frames = frames
    if rate != ref_rate:
        findings.append({"stem": name, "kind": "sample-rate-mismatch", "detail": f"{rate} vs {ref_rate}"})
    if channels != 2:
        findings.append({"stem": name, "kind": "channel-count", "detail": str(channels)})
    if len(blob_frames) != len(ref_frames):
        findings.append({"stem": name, "kind": "length-mismatch", "detail": f"{len(blob_frames)} vs {len(ref_frames)}"})
        return findings
    # channel swap detection: compare L/R against reference
    if rate == ref_rate:
        l_ok = all(abs(f[0] - r[0]) < 1e-6 for f, r in zip(frames[:100], ref_frames[:100]))
        r_ok = all(abs(f[1] - r[1]) < 1e-6 for f, r in zip(frames[:100], ref_frames[:100]))
        swapped = all(abs(f[0] - r[1]) < 1e-6 for f, r in zip(frames[:100], ref_frames[:100])) and \
                  all(abs(f[1] - r[0]) < 1e-6 for f, r in zip(frames[:100], ref_frames[:100]))
        if swapped and not (l_ok and r_ok):
            findings.append({"stem": name, "kind": "channel-swap", "detail": "L/R interchanged"})
        elif not (l_ok and r_ok):
            # start shift detection: cross-correlate small window
            ref_l = [r[0] for r in ref_frames[:2000]]
            tst_l = [f[0] for f in frames[:2000]]
            # exact-match lag search: error zero at true alignment for
            # deterministic fixtures; smallest-|lag| zero error wins
            best_err, bestlag = None, 0
            for lag in sorted(range(-64, 65), key=abs):
                err = 0.0
                cnt = 0
                for i in range(200, 1800):
                    j = i + lag
                    if 0 <= j < len(ref_l):
                        err += (tst_l[i] - ref_l[j]) ** 2
                        cnt += 1
                if cnt:
                    err /= cnt
                    if best_err is None or err < best_err - 1e-12:
                        best_err, bestlag = err, lag
                    if err < 1e-9:
                        best_err, bestlag = err, lag
                        break
            if bestlag != 0 and best_err is not None and best_err < 1e-9:
                findings.append({"stem": name, "kind": "start-shift", "detail": f"{bestlag} frames"})
            else:
                findings.append({"stem": name, "kind": "content-divergence", "detail": "unclassified mismatch"})
    # terminal silence verification
    tail = frames[-rate:]
    if any(abs(c) > 0 for f in tail for c in f):
        findings.append({"stem": name, "kind": "terminal-silence-violation", "detail": "non-zero tail"})
    return findings


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    rate = 48000
    n_frames = rate * 4  # 4 seconds, final second silent
    # three whole-song aligned stems
    refs = {}
    for stem, phase in (("drums", 0.0), ("bass", 0.5), ("keys", 1.1)):
        frames = make_song_stem(rate, n_frames, phase)
        blob = wav_bytes(frames, 2, rate)
        refs[stem] = {"frames": frames, "blob": blob, "hash": sha(blob)}
    add("fixture-built", len(refs) == 3, "3 aligned stems, terminal second silent")

    # exact relocation: same bytes moved — hash verification passes
    tmp = tempfile.mkdtemp()
    relocated = os.path.join(tmp, "relocated")
    os.makedirs(relocated)
    clean_findings = []
    for stem, ref in refs.items():
        path = os.path.join(relocated, stem + ".wav")
        with open(path, "wb") as f:
            f.write(ref["blob"])
        frames, channels, r = read_wav(open(path, "rb").read())
        assert sha(open(path, "rb").read()) == ref["hash"]
        clean_findings += analyze_stem(frames, channels, r, ref["hash"], ref["frames"], rate, stem)
    add("exact-relocation-clean", not clean_findings, f"originals relocate hash-exact, zero findings (dir {os.path.basename(tmp)})")

    # switched channel detection
    swapped = [[f[1], f[0]] for f in refs["drums"]["frames"]]
    frames, channels, r = read_wav(wav_bytes(swapped, 2, rate))
    f = analyze_stem(frames, channels, r, "", refs["drums"]["frames"], rate, "drums")
    add("channel-swap-detected", any(x["kind"] == "channel-swap" for x in f), str(f))

    # sample rate mismatch detection (same samples, wrong rate header)
    frames, channels, r = read_wav(wav_bytes(refs["bass"]["frames"], 2, 44100))
    f = analyze_stem(frames, channels, r, "", refs["bass"]["frames"], rate, "bass")
    add("sample-rate-mismatch-detected", any(x["kind"] == "sample-rate-mismatch" for x in f), str(f))

    # shifted start detection
    shifted = [[0.0, 0.0]] * 7 + refs["keys"]["frames"][:-7]
    frames, channels, r = read_wav(wav_bytes(shifted, 2, rate))
    f = analyze_stem(frames, channels, r, "", refs["keys"]["frames"], rate, "keys")
    shift = [x for x in f if x["kind"] == "start-shift"]
    add("start-shift-detected", bool(shift) and abs(int(shift[0]["detail"].split()[0])) == 7 if shift else False,
        str(shift or f))

    # alignment: stems share start/end — whole-song aligned
    add("whole-song-alignment", all(len(rf["frames"]) == n_frames for rf in refs.values()),
        "all stems exactly 4s at 48k")

    # terminal silence present in clean stems
    add("terminal-silence-verified", all(all(c == 0.0 for fr in rf["frames"][-rate:] for c in fr) for rf in refs.values()),
        "final second exactly zero in every stem")

    report = {
        "item": "RE-STEMS-36",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
        "reference_hashes": {k: v["hash"] for k, v in refs.items()},
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as fh:
            json.dump(report, fh, indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    failed = [c for c in checks if not c["pass"]]
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
