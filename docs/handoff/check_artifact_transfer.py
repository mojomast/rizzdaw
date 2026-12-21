"""Validate exact release-artifact transfer evidence and receiver binding.

Python 3.10+. This checker is transfer-evidence validation only. It does not
validate artifact contents, runtime behavior, or final release acceptance.
"""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import sys

TOOL = "check_artifact_transfer"
HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-fA-F]{64}$")


def add(checks, code, passed, detail):
    checks.append({"code": code, "detail": detail, "status": "passed" if passed else "failed"})
    return passed


def nonblank(value):
    return isinstance(value, str) and bool(value.strip())


def valid_utc_timestamp(value):
    if not isinstance(value, str) or not value.strip():
        return False
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return False
    return parsed.tzinfo is not None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--expected-sha256")
    parser.add_argument("--expected-bytes", type=int)
    parser.add_argument("--expected-receiver")
    parser.add_argument("--expected-source-revision")
    parser.add_argument("--expected-source-tree")
    parser.add_argument("--expected-sender-role")
    parser.add_argument("--expected-transfer-owner-role")
    parser.add_argument("--expected-receiver-role")
    parser.add_argument("--expected-receipt-witness")
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()

    checks = []
    ok = True
    try:
        data = json.loads(args.evidence.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        print(f"ERROR: cannot read evidence JSON: {error}", file=sys.stderr)
        return 2
    if not isinstance(data, dict):
        print("ERROR: evidence root must be an object", file=sys.stderr)
        return 2

    artifact = data.get("artifact") if isinstance(data.get("artifact"), dict) else {}
    transfer = data.get("transfer") if isinstance(data.get("transfer"), dict) else {}
    receiver = transfer.get("receiver_receipt") if isinstance(transfer.get("receiver_receipt"), dict) else {}

    ok &= add(checks, "evidence-schema", data.get("schema_version") == 1 and nonblank(data.get("tool")),
              "evidence has schema_version 1 and a tool identity")
    ok &= add(checks, "evidence-ok", data.get("ok") is True, "evidence records a successful transfer")

    filename = artifact.get("filename")
    actual_sha = artifact.get("sha256")
    declared_sha = artifact.get("declared_sha256")
    byte_count = artifact.get("bytes")
    ok &= add(checks, "artifact-identity-fields", nonblank(filename) and isinstance(byte_count, int) and byte_count > 0
              and isinstance(actual_sha, str) and HEX64.fullmatch(actual_sha) is not None,
              "artifact filename, positive byte count and SHA-256 are present")
    ok &= add(checks, "artifact-declared-hash-match", isinstance(declared_sha, str) and actual_sha == declared_sha,
              "transferred artifact SHA-256 matches its declared sender hash")
    if args.expected_sha256:
        expected_sha = args.expected_sha256.lower()
        ok &= add(checks, "expected-artifact-hash-match", actual_sha == expected_sha,
                  f"artifact SHA-256 matches externally expected hash {expected_sha}")
    if args.expected_bytes is not None:
        ok &= add(checks, "expected-artifact-bytes-match", byte_count == args.expected_bytes,
                  f"artifact byte count matches externally expected count {args.expected_bytes}")

    source_revision = artifact.get("source_revision")
    source_tree = artifact.get("source_tree")
    ok &= add(checks, "source-pin-fields", isinstance(source_revision, str) and HEX40.fullmatch(source_revision) is not None
              and isinstance(source_tree, str) and HEX40.fullmatch(source_tree) is not None,
              "exact source revision and tree are full lowercase hexadecimal object IDs")
    if args.expected_source_revision:
        ok &= add(checks, "expected-source-revision-match", source_revision == args.expected_source_revision,
                  f"artifact source revision matches {args.expected_source_revision}")
    if args.expected_source_tree:
        ok &= add(checks, "expected-source-tree-match", source_tree == args.expected_source_tree,
                  f"artifact source tree matches externally pinned tree {args.expected_source_tree}")

    sender_role = transfer.get("sender_role")
    transfer_owner_role = transfer.get("transfer_owner_role")
    receiver_role = transfer.get("receiver_role")
    ok &= add(checks, "transfer-role-fields", nonblank(sender_role) and nonblank(transfer_owner_role) and nonblank(receiver_role),
              "sender, transfer-owner and receiver roles are independently recorded")
    if args.expected_sender_role:
        ok &= add(checks, "expected-sender-role-match", sender_role == args.expected_sender_role,
                  f"sender role matches {args.expected_sender_role}")
    if args.expected_transfer_owner_role:
        ok &= add(checks, "expected-transfer-owner-role-match", transfer_owner_role == args.expected_transfer_owner_role,
                  f"transfer-owner role matches {args.expected_transfer_owner_role}")
    if args.expected_receiver_role:
        ok &= add(checks, "expected-receiver-role-match", receiver_role == args.expected_receiver_role,
                  f"receiver role matches {args.expected_receiver_role}")

    delivered_to = transfer.get("delivered_to_session")
    ok &= add(checks, "receiver-identity-present", nonblank(delivered_to), "recipient session identity is present")
    if args.expected_receiver:
        ok &= add(checks, "expected-receiver-match", delivered_to == args.expected_receiver,
                  f"artifact was delivered to expected receiver {args.expected_receiver}")
    ok &= add(checks, "transfer-chain-verified", transfer.get("origin_sha256_verified") is True
              and transfer.get("vm_sha256_verified") is True,
              "sender-origin and post-transfer digests were both verified")
    ok &= add(checks, "delivery-route-present", nonblank(transfer.get("delivery_attachment"))
              or nonblank(transfer.get("delivery_reference")),
              "a delivery attachment or receiver-visible delivery reference is recorded")

    ok &= add(checks, "receiver-receipt-present", bool(receiver), "receiver independently reported artifact receipt")
    if receiver:
        receiver_sha = receiver.get("sha256")
        receiver_bytes = receiver.get("bytes")
        witness_role = receiver.get("witness_role")
        witness_session = receiver.get("witness_session")
        reported_by = receiver.get("reported_by")
        ok &= add(checks, "receipt-witness-role-match", nonblank(witness_role) and witness_role == receiver_role,
                  "receipt witness role independently matches the intended receiver role")
        if args.expected_receiver_role:
            ok &= add(checks, "receipt-witness-expected-role-match", witness_role == args.expected_receiver_role,
                      "receipt witness role matches the externally expected receiver role")
        ok &= add(checks, "receipt-witness-session-match", nonblank(witness_session) and witness_session == delivered_to,
                  "receipt witness session matches the delivery destination")
        ok &= add(checks, "receipt-witness-present", nonblank(reported_by), "receipt witness identity is present")
        if args.expected_receipt_witness:
            ok &= add(checks, "expected-receipt-witness-match", reported_by == args.expected_receipt_witness,
                      "receipt witness identity matches the externally expected witness")
        ok &= add(checks, "receipt-time-present", valid_utc_timestamp(receiver.get("reported_at_utc")),
                  "receiver receipt carries a parseable timezone-aware UTC timestamp")
        ok &= add(checks, "receiver-digest-match", receiver_sha == actual_sha,
                  "receiver whole-artifact SHA-256 matches transferred artifact")
        ok &= add(checks, "receiver-byte-count-match", receiver_bytes == byte_count,
                  "receiver byte count matches transferred artifact")
        if args.expected_sha256:
            ok &= add(checks, "receiver-expected-hash-match", receiver_sha == args.expected_sha256.lower(),
                      "receiver digest matches the externally expected hash")
        if args.expected_bytes is not None:
            ok &= add(checks, "receiver-expected-bytes-match", receiver_bytes == args.expected_bytes,
                      "receiver byte count matches the externally expected count")

    scope = data.get("scope")
    ok &= add(checks, "non-acceptance-scope-explicit", nonblank(scope) and "not" in scope.lower() and "acceptance" in scope.lower(),
              "evidence explicitly states that transfer is not runtime/final acceptance")

    report = {
        "schema_version": 1,
        "tool": TOOL,
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "evidence": str(args.evidence),
        "artifact_sha256": actual_sha,
        "artifact_bytes": byte_count,
        "delivered_to_session": delivered_to,
        "checks": checks,
        "passed_count": sum(1 for item in checks if item["status"] == "passed"),
        "failed_count": sum(1 for item in checks if item["status"] == "failed"),
        "ok": ok,
    }
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    for item in checks:
        print(("PASS" if item["status"] == "passed" else "FAIL") + f" {item['code']}: {item['detail']}")
    print(f"artifact-transfer: {report['passed_count']} passed, {report['failed_count']} failed")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
