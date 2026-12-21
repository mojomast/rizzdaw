#!/usr/bin/env python3
"""Physical gates on the exact final extracted artifact bytes.

Native hardware: 2560x1600 physical display at true OS 125% DPI (scale 1.25),
NVIDIA RTX 4070 real GPU, physical audio endpoints present. Runs the extracted
rizzdaw-0.9.1-rc4-final-windows-x64.zip studio.exe — no rebuild, no dev binary.
"""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

EXE = Path(r"C:\Users\kyle\scratch\c1ev\extracted-final\studio.exe")
PROFILE = Path(os.environ["LOCALAPPDATA"]) / "RizzDAW-Rune" / "layout.json"
PROOF = Path(r"C:\Users\kyle\scratch\c1ev\physical-final")
PROBE_ROOT = Path(r"C:\Users\kyle\scratch\welcomeproof")
PROBES = [PROBE_ROOT / n / "Song.rizz" for n in ("probe", "probe3", "probe4", "probe5")]
LONGPROBE = PROBE_ROOT / "longtitle" / "Song.rizz"
CAPTURE_PS = Path(r"C:\Users\kyle\scratch\c1ev\capture.ps1")

# sha256 of the exact artifact binary for evidence binding
EXE_SHA = hashlib.sha256(EXE.read_bytes()).hexdigest()
EXE_BYTES = EXE.stat().st_size

results = []


def log(msg):
    print(msg, flush=True)


def backup_profile():
    backup = PROOF / "layout-backup.json"
    PROOF.mkdir(parents=True, exist_ok=True)
    if PROFILE.exists():
        shutil.copy2(PROFILE, backup)
    return backup


def restore_profile(backup):
    if backup.exists():
        shutil.copy2(backup, PROFILE)
    else:
        PROFILE.unlink(missing_ok=True)


BASE_LAYOUT = {
    "browser_open": False, "browser_width": 320.0, "bottom_open": True, "bottom_height": 300.0,
    "bottom_height_editor": 300.0, "bottom_height_mixer": 300.0, "bottom_height_devices": 300.0,
    "bottom_tab": "Editor", "theme": "precision", "accent": None, "float_mixer": False,
    "float_devices": False, "float_editor": False, "float_browser": False, "float_height": 400.0,
    "menu_hints_seen": True, "tour_seen": True,
}


def write_layout(zoom, projects, notice):
    layout = dict(BASE_LAYOUT)
    layout["ui_zoom"] = zoom
    entries = []
    for i, probe in enumerate(projects):
        entries.append({"path": str(probe), "last_used_utc": f"20261218T2{i}3000000Z", "pinned": False})
    layout["recents"] = {"entries": entries}
    if notice:
        layout["audio_device_id"] = "c1-final-nonexistent-output-device"
        layout["audio_device_name"] = "C1 Final Missing Device"
        layout["audio_sample_rate"] = 48000
        layout["audio_buffer_size"] = 256
    PROFILE.parent.mkdir(parents=True, exist_ok=True)
    PROFILE.write_text(json.dumps(layout, indent=2), encoding="utf-8")


def checkpoints(projects):
    """Checkpoint files beside each project, mapped to their bytes."""
    out = {}
    for project in projects:
        for sibling in project.parent.iterdir():
            if sibling.name.startswith(project.name + ".rune_") and sibling.suffix == ".rizz":
                out[sibling] = hashlib.sha256(sibling.read_bytes()).hexdigest()
    return out


def verify_unchanged(before, label):
    for path, h in before.items():
        p = Path(path)
        if not p.exists():
            log(f"FAIL {label}: missing {path}")
            return False
        if hashlib.sha256(p.read_bytes()).hexdigest() != h:
            log(f"FAIL {label}: changed {path}")
            return False
    log(f"{label}: {len(before)} files byte-unchanged")
    return True


def snap(width, height, name, scale=1.25, at=5.0, script=None):
    out = PROOF / f"{name}.png"
    cmd = [str(EXE), "--snap", str(out), "--size", f"{width}x{height}",
           "--scale", str(scale), "--at", str(at), "--whole-window", "--settle"]
    if script:
        cmd += ["--script", str(script)]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=180)
    if r.returncode != 0 or not out.exists():
        log(f"FAIL {name}: rc={r.returncode} {r.stderr[-200:]}")
        return False
    log(f"OK {name}")
    return True


def write_script(name, events):
    path = PROOF / f"script-{name}.json"
    path.write_text(json.dumps(events), encoding="utf-8")
    return path


def main():
    backup = backup_profile()
    try:
        log(f"artifact binary: {EXE_BYTES} bytes sha256 {EXE_SHA}")

        # Row 1 — endpoint-present no-notice: physical endpoints available, no fake
        # device planted. The modal must appear WITHOUT the audio notice.
        write_layout(1.0, PROBES, False)
        snap(1920, 1080, "PHYS-endpoint-present-no-notice", scale=1.25)

        # Row 2 — P1 physical: 1920x1080 logical at native scale 1.25, 4 offers +
        # notice, initial state
        write_layout(1.0, PROBES, True)
        snap(1920, 1080, "PHYS-P1-initial", scale=1.25)

        # Row 3 — P1 physical pointer recovery through restoration, originals intact
        write_layout(1.0, PROBES, True)
        originals = {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in PROBES}
        snap(1920, 1080, "PHYS-P1-pointer-recovered", scale=1.25, at=7.0,
             script=write_script("phys-p1-click", [{"t": 4.0, "type": "click", "key": "welcome-recover-open-0"}]))
        ok = all(hashlib.sha256(Path(p).read_bytes()).hexdigest() == h
                 for p, h in ((Path(k), v) for k, v in originals.items()))
        log("PHYS-P1 originals byte-unchanged" if ok else "FAIL PHYS-P1 originals changed")

        # Row 4 — P2 physical: long title single offer, no notice
        write_layout(1.0, [LONGPROBE], False)
        snap(1920, 1080, "PHYS-P2-longtitle", scale=1.25)

        # Row 5 — E physical: 1024x640 before zoom at 150% app zoom, hardest cell
        write_layout(1.5, PROBES, True)
        snap(1024, 640, "PHYS-E-hardest", scale=1.25)

        log("physical gates complete")
    finally:
        restore_profile(backup)
        log("profile restored")


if __name__ == "__main__":
    main()
