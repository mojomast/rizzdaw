"""Fixture tests for check_artifact_transfer.py (Python 3.10+).

Uses the exact R4 transfer evidence as the positive fixture and verifies that
changed-artifact and wrong-receiver mutations fail closed. This is checker
evidence only; it does not validate release artifact contents or runtime behavior.
"""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

SCRIPT = Path(__file__).resolve().parent / "check_artifact_transfer.py"
POSITIVE = Path(__file__).resolve().parent.parent / "evidence" / "091-usability-r4-artifact-transfer.json"
SHA = "a66f8393026a053ab5e6ffc5fe051f61c05c8b1ee43a51737d2626ddc7bbc978"
BYTES = 88135434
RECEIVER = "8586c001a9014d108028e349ae196b57"
SOURCE = "f92979da49343cd9c739439d4b2fa7e89d178b4a"
TREE = "f49b14386ff4fc475e501f243b290cb473018eef"
SENDER_ROLE = "windows-integrator"
TRANSFER_OWNER_ROLE = "release-engineering"
RECEIVER_ROLE = "windows-verification"
WITNESS = "Windows Verification Agent session 8586c001a9014d108028e349ae196b57"


def run_checker(path, expected_sha=SHA, expected_bytes=BYTES, receiver=RECEIVER):
    report = path.with_suffix(".check.json")
    cmd = [
        sys.executable, "-B", str(SCRIPT), str(path),
        "--expected-sha256", expected_sha,
        "--expected-bytes", str(expected_bytes),
        "--expected-receiver", receiver,
        "--expected-source-revision", SOURCE,
        "--expected-source-tree", TREE,
        "--expected-sender-role", SENDER_ROLE,
        "--expected-transfer-owner-role", TRANSFER_OWNER_ROLE,
        "--expected-receiver-role", RECEIVER_ROLE,
        "--expected-receipt-witness", WITNESS,
        "--json", str(report),
    ]
    result = subprocess.run(cmd, capture_output=True, text=True)
    data = json.loads(report.read_text(encoding="utf-8")) if report.exists() else None
    return result, data


def mutate_positive(path, mutator):
    data = json.loads(POSITIVE.read_text(encoding="utf-8"))
    mutator(data)
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def failed_codes(report):
    return {item["code"] for item in report["checks"] if item["status"] == "failed"} if report else set()


def expect(name, condition, detail):
    if not condition:
        raise AssertionError(f"{name}: {detail}")
    print(f"PASS {name}")


def main():
    temp = Path(tempfile.mkdtemp(prefix="artifact-transfer-fixtures-"))
    try:
        positive = temp / "positive.json"
        shutil.copyfile(POSITIVE, positive)
        result, report = run_checker(positive)
        expect("exact-r4-positive", result.returncode == 0 and report and report["ok"] and report["passed_count"] == 29,
               result.stdout + result.stderr)

        changed = temp / "changed-artifact.json"
        def change_hash(data):
            data["artifact"]["sha256"] = "0" * 64
        mutate_positive(changed, change_hash)
        result, report = run_checker(changed)
        codes = failed_codes(report)
        expect("changed-artifact-rejected", result.returncode == 1 and "expected-artifact-hash-match" in codes
               and "receiver-digest-match" in codes, result.stdout + result.stderr)

        wrong_receiver = temp / "wrong-receiver.json"
        def wrong_session(data):
            data["transfer"]["delivered_to_session"] = "00000000000000000000000000000000"
        mutate_positive(wrong_receiver, wrong_session)
        result, report = run_checker(wrong_receiver)
        expect("wrong-receiver-rejected", result.returncode == 1 and "expected-receiver-match" in failed_codes(report),
               result.stdout + result.stderr)

        missing_receipt = temp / "missing-receipt.json"
        def remove_receipt(data):
            data["transfer"].pop("receiver_receipt", None)
        mutate_positive(missing_receipt, remove_receipt)
        result, report = run_checker(missing_receipt)
        expect("missing-receiver-receipt-rejected", result.returncode == 1 and "receiver-receipt-present" in failed_codes(report),
               result.stdout + result.stderr)

        changed_bytes = temp / "changed-bytes.json"
        def change_bytes(data):
            data["artifact"]["bytes"] = BYTES + 1
        mutate_positive(changed_bytes, change_bytes)
        result, report = run_checker(changed_bytes)
        codes = failed_codes(report)
        expect("changed-byte-count-rejected", result.returncode == 1 and "expected-artifact-bytes-match" in codes
               and "receiver-byte-count-match" in codes, result.stdout + result.stderr)

        missing_witness = temp / "missing-witness.json"
        def remove_witness(data):
            data["transfer"]["receiver_receipt"].pop("reported_by", None)
        mutate_positive(missing_witness, remove_witness)
        result, report = run_checker(missing_witness)
        expect("missing-receipt-witness-rejected", result.returncode == 1 and "receipt-witness-present" in failed_codes(report),
               result.stdout + result.stderr)

        relay_witness = temp / "intermediate-relay-witness.json"
        def replace_witness(data):
            data["transfer"]["receiver_receipt"]["reported_by"] = "Intermediate relay"
        mutate_positive(relay_witness, replace_witness)
        result, report = run_checker(relay_witness)
        expect("intermediate-relay-witness-rejected", result.returncode == 1 and "expected-receipt-witness-match" in failed_codes(report),
               result.stdout + result.stderr)

        wrong_tree = temp / "wrong-source-tree.json"
        def replace_tree(data):
            data["artifact"]["source_tree"] = "a" * 40
        mutate_positive(wrong_tree, replace_tree)
        result, report = run_checker(wrong_tree)
        expect("changed-source-tree-rejected", result.returncode == 1 and "expected-source-tree-match" in failed_codes(report),
               result.stdout + result.stderr)

        swapped = temp / "sender-receiver-swap.json"
        def swap_roles(data):
            transfer = data["transfer"]
            transfer["sender_role"], transfer["receiver_role"] = transfer["receiver_role"], transfer["sender_role"]
        mutate_positive(swapped, swap_roles)
        result, report = run_checker(swapped)
        codes = failed_codes(report)
        expect("sender-receiver-swap-rejected", result.returncode == 1 and "expected-sender-role-match" in codes
               and "expected-receiver-role-match" in codes and "receipt-witness-role-match" in codes,
               result.stdout + result.stderr)
    finally:
        shutil.rmtree(temp, ignore_errors=True)
    print("artifact-transfer fixtures: 9 passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
