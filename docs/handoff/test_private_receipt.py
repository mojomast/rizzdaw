"""Fixture tests for check_private_receipt.py (Python 3.10+)."""

import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile

SCRIPT = Path(__file__).resolve().parent / "check_private_receipt.py"
SHA = "84d89877f0d4041efb6bf91a16f0248f2fd573e6af05c19f96bedb9f882f7882"
REV = "1" * 40
TREE = "2" * 40


def record():
    events = []
    stages = ("BUILD_COMPLETE", "ARTIFACT_HASHED", "TRANSFER_INITIATED", "AVAILABLE_TO_RECEIVER",
              "RECEIVER_HASH_VERIFIED", "VERIFICATION_CLAIMED", "VERIFICATION_COMPLETE", "ACCEPTED")
    for i, stage in enumerate(stages):
        actor = "Windows Integrator" if i < 2 else "Release Engineering" if i == 2 else "Windows Verification"
        row = {"stage": stage, "actor": actor, "evidence": f"evidence {stage}", "sha256": SHA}
        if stage == "RECEIVER_HASH_VERIFIED":
            row.update(observed_bytes=10, observed_sha256=SHA)
        if i >= 5:
            row["scope"] = "final verification scope"
        events.append(row)
    return {
        "sender": "Windows Integrator",
        "delivery_owner": "Release Engineering",
        "receiver": "Windows Verification",
        "mechanism": "Private Devin attachment",
        "artifact": {"product": "RizzDAW Studio", "profile": "final", "platform": "Windows x64",
                     "revision": REV, "tree": TREE, "name": "final.zip", "bytes": 10, "sha256": SHA},
        "events": events,
    }


def run(data, *args):
    with tempfile.TemporaryDirectory(prefix="private-receipt-") as td:
        path = Path(td) / "record.json"
        path.write_text(json.dumps(data), encoding="utf-8")
        return subprocess.run([sys.executable, "-B", str(SCRIPT), str(path), *args], capture_output=True, text=True)

def write_payload(tmp, name="final.zip"):
    path = tmp / name
    path.write_bytes(b"0123456789")
    return path


CORRECT_PINS = ("--expected-receiver", "Windows Verification", "--expected-revision", REV,
                "--expected-tree", TREE, "--expected-sha256", SHA, "--expected-bytes", "10")


def run_with_files(data, sender, local, tmp, name, scope="final verification scope", mechanism="Private Devin attachment", extra_args=()):
    src = tmp / f"{name}.json"
    sender_path = tmp / f"{name}-sender.json"
    src.write_text(json.dumps(data), encoding="utf-8")
    sender_path.write_text(json.dumps(sender), encoding="utf-8")
    return subprocess.run([sys.executable, "-B", str(SCRIPT), str(src), "--local", str(local),
                           "--sender-log", str(sender_path), "--expected-scope", scope,
                           "--expected-mechanism", mechanism, *CORRECT_PINS, *extra_args], capture_output=True, text=True)


def expect(name, condition, detail):
    if not condition:
        raise AssertionError(f"{name}: {detail}")
    print(f"PASS {name}")


def main():
    valid = record()
    result = run(valid, "--require-complete", "--expected-receiver", "Windows Verification",
                 "--expected-revision", REV, "--expected-tree", TREE, "--expected-sha256", SHA, "--expected-bytes", "10")
    expect("valid-complete-receipt", result.returncode == 0 and '"event_count": 8' in result.stdout, result.stdout + result.stderr)

    invalid = copy.deepcopy(valid)
    invalid["events"] = invalid["events"][:5]
    result = run(invalid, "--require-complete")
    expect("incomplete-receipt-rejected", result.returncode == 2 and "eight-stage" in result.stderr, result.stdout + result.stderr)

    invalid = copy.deepcopy(valid)
    invalid["events"][4]["actor"] = "Release Engineering"
    result = run(invalid)
    expect("wrong-witness-rejected", result.returncode == 2 and "wrong witness" in result.stderr, result.stdout + result.stderr)

    invalid = copy.deepcopy(valid)
    invalid["events"][-1]["sha256"] = "b" * 64
    result = run(invalid)
    expect("changed-artifact-rejected", result.returncode == 2 and "artifact changed" in result.stderr, result.stdout + result.stderr)

    invalid = copy.deepcopy(valid)
    invalid["artifact"]["tree"] = "3" * 40
    result = run(invalid, "--expected-tree", TREE)
    expect("wrong-tree-rejected", result.returncode == 2 and "artifact tree mismatch" in result.stderr, result.stdout + result.stderr)

    invalid = copy.deepcopy(valid)
    invalid["receiver"] = "Windows Integrator"
    result = run(invalid)
    expect("nonindependent-receiver-rejected", result.returncode == 2 and "independent receiver" in result.stderr, result.stdout + result.stderr)

    result = run(valid, "--expected-receiver", "Wrong Receiver")
    expect("expected-receiver-mismatch-rejected", result.returncode == 2 and "receiver mismatch" in result.stderr, result.stdout + result.stderr)

    invalid = copy.deepcopy(valid)
    invalid["events"][-1]["stage"] = "REJECTED"
    result = run(invalid, "--require-complete")
    expect("rejected-verdict-not-accepted", result.returncode == 2 and "final ACCEPTED" in result.stderr, result.stdout + result.stderr)

    invalid = copy.deepcopy(valid)
    invalid["events"][6]["scope"] = "different scope"
    result = run(invalid)
    expect("changed-scope-rejected", result.returncode == 2 and "verification scope changed" in result.stderr, result.stdout + result.stderr)

    with tempfile.TemporaryDirectory(prefix="private-receipt-acceptance-") as td:
        acceptance_tmp = Path(td)
        local = write_payload(acceptance_tmp)
        sender = copy.deepcopy(valid)
        sender["events"] = sender["events"][:3]
        result = run_with_files(valid, sender, local, acceptance_tmp, "valid-acceptance")
        expect("valid-cross-log-acceptance", result.returncode == 0 and '"event_count": 8' in result.stdout, result.stdout + result.stderr)

        substitutions = []
        bad = copy.deepcopy(valid); bad["artifact"]["profile"] = "different"; substitutions.append(("profile", bad))
        bad = copy.deepcopy(valid); bad["artifact"]["platform"] = "different"; substitutions.append(("platform", bad))
        bad = copy.deepcopy(valid); bad["delivery_owner"] = "different"; bad["events"][2]["actor"] = "different"; substitutions.append(("delivery-owner", bad))
        bad = copy.deepcopy(valid); bad["events"][2]["evidence"] = "substituted transfer"; substitutions.append(("sender-event", bad))
        bad = copy.deepcopy(valid)
        for row in bad["events"][5:]: row["scope"] = "smoke only"
        substitutions.append(("scope", bad))
        bad = copy.deepcopy(valid); bad["events"][-1]["stage"] = "REJECTED"; substitutions.append(("rejected", bad))
        for key, bad_record in substitutions:
            consistent = run(bad_record)
            result = run_with_files(bad_record, sender, local, acceptance_tmp, f"bad-{key}")
            expect(f"cross-log-{key}-rejected", consistent.returncode == 0 and result.returncode == 2, (consistent.stdout + consistent.stderr) + (result.stdout + result.stderr))

        result = run_with_files(valid, sender, local, acceptance_tmp, "wrong-route", mechanism="wrong route")
        expect("wrong-route-rejected", result.returncode == 2 and "unexpected delivery mechanism" in result.stderr, result.stdout + result.stderr)
        local.write_bytes(b"9876543210")
        result = run_with_files(valid, sender, local, acceptance_tmp, "wrong-local")
        expect("wrong-local-digest-rejected", result.returncode == 2 and "wrong local digest" in result.stderr, result.stdout + result.stderr)

        local.write_bytes(b"0123456789")
        result = run_with_files(valid, sender, local, acceptance_tmp, "mixed-correct-pins")
        expect("mixed-correct-pins-accepted", result.returncode == 0, result.stdout + result.stderr)
        wrong_tree = ("--expected-tree", "0" * 40)
        result = run_with_files(valid, sender, local, acceptance_tmp, "mixed-wrong-tree", extra_args=wrong_tree)
        expect("mixed-wrong-tree-rejected", result.returncode == 2 and "artifact tree mismatch" in result.stderr, result.stdout + result.stderr)
        wrong_receiver = ("--expected-receiver", "fixture")
        result = run_with_files(valid, sender, local, acceptance_tmp, "mixed-wrong-receiver", extra_args=wrong_receiver)
        expect("mixed-wrong-receiver-rejected", result.returncode == 2 and "receiver mismatch" in result.stderr, result.stdout + result.stderr)

        direct = subprocess.run([sys.executable, "-B", str(SCRIPT), str(acceptance_tmp / "mixed-correct-pins.json"),
                                 "--local", str(local), "--sender-log", str(acceptance_tmp / "mixed-correct-pins-sender.json"),
                                 "--expected-scope", "final verification scope", "--expected-mechanism", "Private Devin attachment"],
                                capture_output=True, text=True)
        expect("missing-all-mixed-pins-rejected", direct.returncode == 2 and "missing expected receiver pin" in direct.stderr, direct.stdout + direct.stderr)
        direct = subprocess.run([sys.executable, "-B", str(SCRIPT), str(acceptance_tmp / "mixed-correct-pins.json"),
                                 "--local", str(local), "--sender-log", str(acceptance_tmp / "mixed-correct-pins-sender.json"),
                                 "--expected-scope", "final verification scope", "--expected-mechanism", "Private Devin attachment",
                                 "--expected-receiver", "Windows Verification", "--expected-revision", REV,
                                 "--expected-sha256", SHA, "--expected-bytes", "10"],
                                capture_output=True, text=True)
        expect("missing-tree-pin-rejected", direct.returncode == 2 and "missing expected tree pin" in direct.stderr, direct.stdout + direct.stderr)

    print("private-receipt fixtures: 23 passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
