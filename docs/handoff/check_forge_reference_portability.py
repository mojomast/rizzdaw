#!/usr/bin/env python3
"""RE-AUDIO-11 offline musical-reference portability checker.

Validates the shared Forge Lab portable musical reference contract and proves,
with synthetic comparisons only (no host reruns), that the pinned reference
comparison harness rejects: swapped channel order, changed sample format,
changed schedule, wrong preset and missing frames. No adapter edits, no
rendering, no package production.
"""
import argparse
import contextlib
import copy
import io
import json
import re
import subprocess
import sys
import tarfile
import tempfile
from hashlib import sha256
from pathlib import Path

LAB_FILES = [
    "crates/rizz-engine/examples/forge_lab.py",
    "crates/rizz-engine/examples/forge_lab_build.py",
    "docs/evidence/forge-lab-portable.json",
    "docs/evidence/forge-lab.md",
]
LIBRARY = "crates/rizz-dsp/src/forge/presets/library.rs"

COMPARE_FIELD_ORDER = "['name', 'recipe_blake3', 'hz', 'frames', 'schedule_id', 'pcm_sha256', 'pending_tail']"


def sha256_bytes(data):
    return sha256(data).hexdigest()


def read_revision(repo, revision, paths):
    raw = subprocess.run(
        ["git", "-C", str(repo), "archive", revision, "--"] + paths,
        check=True, capture_output=True,
    ).stdout
    files = {}
    with tarfile.open(fileobj=io.BytesIO(raw)) as archive:
        for member in archive.getmembers():
            if member.isfile():
                files[member.name] = archive.extractfile(member).read()
    missing = [path for path in paths if path not in files]
    if missing:
        raise ValueError(f"missing files at {revision}: {missing}")
    tree = subprocess.run(
        ["git", "-C", str(repo), "rev-parse", f"{revision}^{{tree}}"],
        check=True, capture_output=True, text=True,
    ).stdout.strip()
    return {"files": files, "tree": tree}


def add(checks, code, ok, detail):
    checks.append({"code": code, "status": "passed" if ok else "failed", "detail": detail})
    return bool(ok)


def strict_json(raw, label):
    try:
        return json.loads(raw)
    except Exception as error:
        raise ValueError(f"invalid JSON in {label}: {error}")


def load_lab_module(files, tmp):
    # forge_lab_build computes ROOT = HERE.parents[2] at import time, so the
    # extracted harness must sit at least three directories deep.
    nest = Path(tmp) / "x" / "y" / "z"
    nest.mkdir(parents=True)
    for name in ("forge_lab.py", "forge_lab_build.py"):
        key = f"crates/rizz-engine/examples/{name}"
        (nest / name).write_bytes(files[key])
    sys.path.insert(0, str(nest))
    try:
        import forge_lab
        return forge_lab
    finally:
        sys.path.remove(str(nest))


def synth_pcm(frames, seed=0.0):
    """Deterministic stereo float32 PCM with L != R already at frame 0."""
    import numpy as np
    t = np.arange(frames, dtype=np.float64)
    left = 0.3 * np.sin(t * 0.11 + seed) + 0.2
    right = -0.25 * np.sin(t * 0.07 + seed) - 0.15
    out = np.empty((frames, 2), dtype="<f4")
    out[:, 0] = left
    out[:, 1] = right
    return out


def synth_schedule(hz, frames):
    return {
        "version": 1,
        "fixture": "portable",
        "hz": hz,
        "frames": frames,
        "channel": 0,
        "notes": [
            {"note_id": 0, "on": 0, "off": min(1000, frames), "pitch": 38, "tick": 0,
             "velocity": 0.8188976645469666, "velocity_midi": 104},
            {"note_id": 1, "on": 100, "off": min(1500, frames), "pitch": 45, "tick": 240,
             "velocity": 0.4330708682537079, "velocity_midi": 55},
        ],
        "sustain": [],
        "transport": [{"bpm": 120, "frame": 0, "ppq": 0}],
        "linear_normalized": {},
    }


def block_hashes(pcm_bytes, frames, block=1024):
    rows = []
    stride = block * 2 * 4
    for start in range(0, frames, block):
        rows.append(sha256_bytes(pcm_bytes[start * 8:(start * 8) + stride]))
    return rows


def write_bank(root, lab, program, name, pcm, hz, recipe, wav_format="f4"):
    """Write one synthetic one-row report bank. Returns the row."""
    import numpy as np
    from scipy.io import wavfile
    root = Path(root)
    root.mkdir(parents=True, exist_ok=True)
    frames = int(pcm.shape[0])
    schedule = synth_schedule(hz, frames)
    pcm_bytes = pcm.astype("<f4").tobytes() if wav_format == "f4" else pcm.tobytes()
    row = {
        "program": program,
        "fixture": "portable",
        "name": name,
        "hz": hz,
        "frames": frames,
        "blocks": block_hashes(pcm_bytes, frames),
        "recipe_blake3": recipe,
        "pcm_sha256": sha256_bytes(pcm_bytes),
        "pending_tail": False,
        "schedule_id": lab.stamp(schedule),
    }
    report = {
        "identity": {"synthetic": True},
        "summary": {"count": 1, "reused": 0},
        "schedules": {"portable": schedule},
        "rows": [row],
    }
    (root / "report.json").write_bytes(lab.encode(report))
    wavfile.write(root / f"{program:03}-portable.wav", hz, pcm)
    return row


def run_compare(lab, left, right):
    """Run the pinned compare() in process. Returns (accepted, output, error)."""
    out = io.StringIO()
    error = None
    code = None
    with contextlib.redirect_stdout(out):
        try:
            code = lab.compare(Path(left), Path(right))
        except Exception as exc:  # rejection by refusal: unbound/unpaired/truncated
            error = f"{type(exc).__name__}: {exc}"
    text = out.getvalue()
    accepted = code == 0 and error is None
    return accepted, text, error


def validate(repo, browser_revision, playable_revision, lab_revision):
    checks = []
    context = {}
    ok = True

    lab = read_revision(repo, lab_revision, LAB_FILES)
    browser = read_revision(repo, browser_revision, [LIBRARY])
    playable = read_revision(repo, playable_revision, [LIBRARY])
    context["lab_revision"] = lab_revision
    context["lab_tree"] = lab["tree"]
    context["browser_revision"] = browser_revision
    context["browser_tree"] = browser["tree"]
    context["playable_revision"] = playable_revision
    context["playable_tree"] = playable["tree"]
    context["harness_sha256"] = sha256_bytes(lab["files"]["crates/rizz-engine/examples/forge_lab.py"])
    context["reference_sha256"] = sha256_bytes(lab["files"]["docs/evidence/forge-lab-portable.json"])
    ok &= add(checks, "forge-reference-inputs-present", True,
              "pinned lab harness/reference and B/T preset libraries are present")

    # Reference artifact structural validation.
    artifact_errors = []
    ref = strict_json(lab["files"]["docs/evidence/forge-lab-portable.json"], "portable reference")
    try:
        if ref.get("schema") != 1:
            artifact_errors.append("schema is not 1")
        schedules = ref["schedules"]
        if sorted(schedules, key=int) != ["44100", "48000", "88200", "96000"]:
            artifact_errors.append(f"rates are {sorted(schedules, key=int)}")
        for hz_text, score in schedules.items():
            hz = int(hz_text)
            if score.get("version") != 1 or score.get("fixture") != "portable" or score.get("hz") != hz:
                artifact_errors.append(f"{hz}: bad schedule header")
            if len(score.get("notes", [])) != 8:
                artifact_errors.append(f"{hz}: expected 8 notes")
            if not score.get("transport") or score["transport"][0].get("bpm") != 120:
                artifact_errors.append(f"{hz}: missing 120 BPM transport")
            for note in score.get("notes", []):
                if not (0 <= note["on"] < note["off"] <= score["frames"]):
                    artifact_errors.append(f"{hz}: note {note.get('note_id')} outside frames")
                if round(note["velocity"] * 127) != note["velocity_midi"]:
                    artifact_errors.append(f"{hz}: note {note.get('note_id')} velocity/midi mismatch")
        rows = ref["comparisons"]
        hexes = re.compile(r"^[0-9a-f]{64}$")
        if len(rows) != 32:
            artifact_errors.append(f"expected 32 comparisons, found {len(rows)}")
        for row in rows:
            if str(row["hz"]) not in schedules or not (0 <= row["program"] < 128):
                artifact_errors.append(f"bad row coordinates {row.get('hz')}/{row.get('program')}")
            for key in ("recipe_blake3", "live_pcm", "score_pcm"):
                if not hexes.match(str(row.get(key, ""))):
                    artifact_errors.append(f"row {row.get('program')}/{row.get('hz')} bad {key}")
            if row["live_pcm"] != row["score_pcm"] or row["first_difference"] is not None:
                artifact_errors.append(f"row {row.get('program')}/{row.get('hz')} is not accepted parity")
            if not (isinstance(row["live_block"], int) and isinstance(row["score_block"], int)
                    and row["live_block"] > 0 and row["score_block"] > 0):
                artifact_errors.append(f"row {row.get('program')}/{row.get('hz')} bad blocks")
    except (KeyError, TypeError, ValueError) as error:
        artifact_errors.append(str(error))
    ok &= add(checks, "forge-reference-artifact-valid", not artifact_errors,
              "reference has schema 1, four rates x eight notes with consistent velocities, "
              "32 accepted parity rows across programs [0,17,32,64,66,79,97,126]"
              if not artifact_errors else f"artifact errors {artifact_errors[:4]}")

    # Static pinning of the harness comparison contract.
    source = lab["files"]["crates/rizz-engine/examples/forge_lab.py"].decode()
    flat = lambda text: "".join(text.split())
    contract_bits = {
        "field_order": flat(COMPARE_FIELD_ORDER) in flat(source),
        "schedule_binding": flat("stamp(report['schedules'][fixture]) != row['schedule_id']") in flat(source),
        "truncation_binding": flat("(row['frames']+1023)//1024") in flat(source),
        "dtype_binding": flat("np.dtype('<f4')") in flat(source),
        "shape_binding": flat("samples.shape != (row['frames'], 2)") in flat(source),
        "pcm_self_binding": flat("sha256(samples.tobytes()).hexdigest() != row['pcm_sha256']") in flat(source),
    }
    missing = [k for k, v in contract_bits.items() if not v]
    context["harness_contract"] = contract_bits
    ok &= add(checks, "forge-reference-harness-contract", not missing,
              "pinned compare: field order name<recipe<hz<frames<schedule<pcm, schedule/block binding, "
              "interleaved LE float32 stereo shape and wav self-binding all present"
              if not missing else f"contract pins missing {missing}")

    # Factory identity binding at B and T.
    def library_names(data):
        names = []
        for line in data.decode().splitlines():
            match = re.match(r'^\s+"([^"]+)",\s"', line)
            if match:
                names.append(match.group(1))
        return names
    bind_errors = []
    for label, rev in (("B", browser), ("T", playable)):
        names = library_names(rev["files"][LIBRARY])
        context[f"factory_preset_count_{label}"] = len(names)
        if len(names) != 128:
            bind_errors.append(f"{label}: expected 128 presets, parsed {len(names)}")
            continue
        for row in ref["comparisons"]:
            if names[row["program"]] != row["name"]:
                bind_errors.append(f"{label}: program {row['program']} is {names[row['program']]!r}, reference says {row['name']!r}")
        if bind_errors:
            break
    ok &= add(checks, "forge-reference-factory-binding", not bind_errors,
              "all eight referenced program/name pairs match the ordered canonical factory library at both B and T"
              if not bind_errors else f"binding errors {sorted(set(bind_errors))[:4]}")

    # Synthetic comparisons through the pinned compare implementation.
    with tempfile.TemporaryDirectory() as tmp:
        labmod = load_lab_module(lab["files"], tmp)
        base = Path(tmp) / "banks"
        hz, frames, program, name = 48000, 2048, 0, "Wobble 1/8T"
        recipe = "cc" * 32
        pcm = synth_pcm(frames)

        def bank(tag, pcm_data, wav_format="f4", row_mutate=None, schedule_mutate=None,
                 restamp=True, wav_data=None):
            root = base / tag
            row = write_bank(root, labmod, program, name, pcm_data, hz, recipe, wav_format)
            report = json.loads((root / "report.json").read_bytes())
            if schedule_mutate:
                schedule_mutate(report["schedules"]["portable"])
                if restamp:
                    report["rows"][0]["schedule_id"] = labmod.stamp(report["schedules"]["portable"])
                (root / "report.json").write_bytes(labmod.encode(report))
            if row_mutate:
                row_mutate(report["rows"][0], report)
                (root / "report.json").write_bytes(labmod.encode(report))
            if wav_data is not None:
                from scipy.io import wavfile
                wavfile.write(root / f"{program:03}-portable.wav", hz, wav_data)
            return root

        left = bank("left", pcm)
        synthetic = {}

        # Positive control: identical banks must be accepted.
        right = bank("parity", copy.deepcopy(pcm))
        accepted, text, error = run_compare(labmod, left, right)
        synthetic["parity"] = {"accepted": accepted, "output": text.strip(), "error": error}
        ok &= add(checks, "forge-reference-synthetic-parity", accepted and "1/1 matched" in text,
                  "identical synthetic banks accepted 1/1 by the pinned compare"
                  if accepted else f"parity failed: {text!r} {error}")

        # Swapped channel order.
        swapped = copy.deepcopy(pcm)
        swapped[:, [0, 1]] = swapped[:, [1, 0]]
        right = bank("swapped", swapped)
        accepted, text, error = run_compare(labmod, left, right)
        rejected = not accepted and (error or "1/1 matched" not in text)
        evidence = (error or "") + text
        synthetic["swapped_channels"] = {"accepted": accepted, "output": text.strip(), "error": error}
        ok &= add(checks, "forge-reference-rejects-swapped-channels",
                  rejected and ("PCM" in evidence or "pcm" in evidence),
                  "channel-swapped PCM rejected with first-differing-frame evidence"
                  if rejected else "channel swap was NOT rejected")

        # Changed sample format: honest float64 rows/wav on the right.
        pcm64 = pcm.astype("<f8")
        right = base / "format"
        write_bank(right, labmod, program, name, pcm64.astype("<f4"), hz, recipe)  # placeholder rows
        # Rewrite honestly: row hashes over the float64 byte stream, wav in float64.
        from scipy.io import wavfile
        report = json.loads((right / "report.json").read_bytes())
        pcm_bytes64 = pcm64.tobytes()
        report["rows"][0]["pcm_sha256"] = sha256_bytes(pcm_bytes64)
        report["rows"][0]["blocks"] = block_hashes(pcm_bytes64, frames)
        (right / "report.json").write_bytes(labmod.encode(report))
        wavfile.write(right / f"{program:03}-portable.wav", hz, pcm64)
        accepted, text, error = run_compare(labmod, left, right)
        rejected = not accepted
        evidence = (error or "") + text
        synthetic["sample_format"] = {"accepted": accepted, "output": text.strip(), "error": error}
        ok &= add(checks, "forge-reference-rejects-sample-format",
                  rejected and ("Unbound audio" in evidence or "PCM" in evidence or "pcm" in evidence),
                  "non-float32-LE representation rejected as unbound audio during divergence"
                  if rejected else "sample format change was NOT rejected")

        # Changed schedule, honestly restamped: rejected on schedule_id before PCM.
        def shift_note(score):
            score["notes"][0]["off"] += 100
        right = bank("schedule", copy.deepcopy(pcm), schedule_mutate=shift_note)
        accepted, text, error = run_compare(labmod, left, right)
        rejected = not accepted and "schedule_id" in text
        synthetic["changed_schedule"] = {"accepted": accepted, "output": text.strip(), "error": error}
        # Dishonest variant: mutated schedule with stale stamp must fail load binding.
        right_bad = bank("schedule-stale", copy.deepcopy(pcm), schedule_mutate=shift_note, restamp=False)
        accepted_bad, text_bad, error_bad = run_compare(labmod, left, right_bad)
        stale_rejected = not accepted_bad and error_bad is not None
        synthetic["changed_schedule_stale_stamp"] = {"accepted": accepted_bad, "output": text_bad.strip(), "error": error_bad}
        ok &= add(checks, "forge-reference-rejects-changed-schedule", rejected and stale_rejected,
                  "honest restamp rejected on schedule_id before PCM; stale stamp rejected at load binding"
                  if rejected and stale_rejected
                  else f"schedule mutation not rejected properly: honest={text!r}/{error}, stale={text_bad!r}/{error_bad}")

        # Wrong preset: name mutation and program-key mutation must each reject.
        def wrong_name(row, report):
            row["name"] = "Long Chute"
        right = bank("wrongname", copy.deepcopy(pcm), row_mutate=wrong_name)
        accepted_name, text_name, error_name = run_compare(labmod, left, right)
        name_rejected = not accepted_name and "name" in text_name

        def wrong_program(row, report):
            row["program"] = 32
        right = bank("wrongprogram", copy.deepcopy(pcm), row_mutate=wrong_program)
        accepted_prog, text_prog, error_prog = run_compare(labmod, left, right)
        prog_rejected = not accepted_prog and (error_prog is not None and "Unpaired" in error_prog or "name" in text_prog)
        synthetic["wrong_preset"] = {
            "name_mutation": {"accepted": accepted_name, "output": text_name.strip(), "error": error_name},
            "program_mutation": {"accepted": accepted_prog, "output": text_prog.strip(), "error": error_prog},
        }
        ok &= add(checks, "forge-reference-rejects-wrong-preset", name_rejected and prog_rejected,
                  "preset name mismatch rejected on name before PCM; wrong program key rejected as unpaired"
                  if name_rejected and prog_rejected
                  else f"preset mutations not rejected: name={text_name!r}, program={text_prog!r}/{error_prog}")

        # Missing frame: honest truncation rejected on frames before PCM.
        truncated = copy.deepcopy(pcm)[:1024]
        right = bank("truncated", truncated)
        accepted, text, error = run_compare(labmod, left, right)
        rejected = not accepted and "frames" in text
        synthetic["missing_frame"] = {"accepted": accepted, "output": text.strip(), "error": error}
        ok &= add(checks, "forge-reference-rejects-missing-frame", rejected,
                  "honest frame truncation rejected on frames field before PCM"
                  if rejected else f"truncation not rejected: {text!r}/{error}")

        context["synthetic_comparisons"] = synthetic

    return ok, checks, context


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", default=".")
    parser.add_argument("--browser-revision", default="3d4b2a915841a6758327c25a004c11078ee27658")
    parser.add_argument("--playable-revision", default="8bd5097a4735f4d2995a71c119b67d812aaa8df8")
    parser.add_argument("--lab-revision", default="84a4d662947d0e2b6dc6fddcbfd26cb9c09f41a2")
    parser.add_argument("--json")
    args = parser.parse_args()

    ok, checks, context = validate(args.repo, args.browser_revision, args.playable_revision, args.lab_revision)
    passed = sum(1 for row in checks if row["status"] == "passed")
    for row in checks:
        print(f"{row['status'].upper()} {row['code']}: {row['detail']}")
    print(f"forge-reference-portability: {passed} passed, {len(checks) - passed} failed")
    result = {
        "tool": "check_forge_reference_portability",
        "schema_version": 1,
        "ok": ok,
        "passed_count": passed,
        "failed_count": len(checks) - passed,
        "checks": checks,
        **context,
    }
    if args.json:
        Path(args.json).write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
