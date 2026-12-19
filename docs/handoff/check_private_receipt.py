"""Validate one private artifact-delivery receipt log, optionally hashing local bytes.

Python 3.10+. This checker requires independent sender/receiver identities,
exact artifact source revision/tree/name/bytes/SHA-256, ordered delivery and
verification stages, receiver-observed size/digest, stable verification scope,
and optionally the final ACCEPTED verdict. It does not execute the artifact.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re

STAGES = ("BUILD_COMPLETE", "ARTIFACT_HASHED", "TRANSFER_INITIATED",
          "AVAILABLE_TO_RECEIVER", "RECEIVER_HASH_VERIFIED", "VERIFICATION_CLAIMED",
          "VERIFICATION_COMPLETE")
IDENTITY = ("product", "profile", "platform", "revision", "tree", "name", "bytes", "sha256")
HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def text(obj, key):
    value = obj.get(key)
    require(isinstance(value, str) and value.strip(), f"missing {key}")
    return value.strip()


def check(record, local=None, expected=None, require_complete=False):
    expected = expected or {}
    sender, receiver, owner, _ = [text(record, k) for k in ("sender", "receiver", "delivery_owner", "mechanism")]
    require(sender.casefold() != receiver.casefold(), "independent receiver required")
    if expected.get("receiver") is not None:
        require(receiver == expected["receiver"], "receiver mismatch")
    artifact = record["artifact"]
    for key in IDENTITY:
        if key != "bytes":
            text(artifact, key)
    require(type(artifact["bytes"]) is int and artifact["bytes"] > 0, "invalid byte length")
    for key, pattern in (("revision", HEX40), ("tree", HEX40), ("sha256", HEX64)):
        require(pattern.fullmatch(artifact[key]), f"invalid {key}")
    for key in ("revision", "tree", "sha256", "bytes"):
        if expected.get(key) is not None:
            require(artifact[key] == expected[key], f"artifact {key} mismatch")
    events = record["events"]
    require(isinstance(events, list) and 1 <= len(events) <= 8, "invalid event count")
    if require_complete:
        require(len(events) == 8, "complete eight-stage receipt required")
    for i, event in enumerate(events):
        stage = text(event, "stage")
        require(stage == STAGES[i] if i < 7 else stage in ("ACCEPTED", "REJECTED"), "stage out of order")
        actor = text(event, "actor")
        require(actor in ((sender,) if i < 2 else (sender, owner) if i == 2 else (receiver,)), "wrong witness")
        text(event, "evidence")
        require(event["sha256"] == artifact["sha256"], "artifact changed")
        if i == 4:
            require(event["observed_bytes"] == artifact["bytes"] and type(event["observed_bytes"]) is int
                    and event["observed_sha256"] == artifact["sha256"], "receiver digest/size mismatch")
        if i >= 5:
            require(text(event, "scope") == text(events[5], "scope"), "verification scope changed")
    verdict = stage if len(events) == 8 else None
    if require_complete:
        require(verdict == "ACCEPTED", "final ACCEPTED receipt required")
    local_match = None
    if local:
        require(local.name == artifact["name"] and local.stat().st_size == artifact["bytes"], "wrong local file")
        digest = hashlib.sha256()
        with local.open("rb") as src:
            for chunk in iter(lambda: src.read(1 << 20), b""):
                digest.update(chunk)
        require(digest.hexdigest() == artifact["sha256"], "wrong local digest")
        local_match = True
    return {"stage": stage, "independently_delivered": len(events) >= 5,
            "verdict": verdict, "local_match": local_match, "event_count": len(events)}


def check_acceptance(record, sender_log, expected_scope, expected_mechanism, local, expected=None):
    """Bind an ACCEPTED receipt to the frozen sender events, declared scope and approved route."""
    require(local is not None, "local artifact required")
    require(check(sender_log)["stage"] == "TRANSFER_INITIATED", "expected frozen three-event sender log")
    require(len(sender_log.get("events", [])) == 3, "sender log must contain exactly the first three events")
    for key in ("sender", "delivery_owner", "receiver", "artifact"):
        require(record[key] == sender_log[key], f"changed {key}")
    require(record["events"][:3] == sender_log["events"], "changed sender events")
    require(text(record, "mechanism") == expected_mechanism, "unexpected delivery mechanism")
    expected = dict(expected or {})
    for key in ("receiver", "revision", "tree", "bytes", "sha256"):
        require(key in expected, f"missing expected {key} pin in cross-log acceptance")
    result = check(record, local, expected, require_complete=True)
    require(text(record["events"][5], "scope") == expected_scope, "unexpected verification scope")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("record", type=Path)
    parser.add_argument("--local", type=Path)
    parser.add_argument("--expected-receiver")
    parser.add_argument("--expected-revision")
    parser.add_argument("--expected-tree")
    parser.add_argument("--expected-sha256")
    parser.add_argument("--expected-bytes", type=int)
    parser.add_argument("--require-complete", action="store_true")
    parser.add_argument("--sender-log", type=Path)
    parser.add_argument("--expected-scope")
    parser.add_argument("--expected-mechanism")
    args = parser.parse_args()
    raw_expected = {
        "receiver": args.expected_receiver,
        "revision": args.expected_revision.lower() if args.expected_revision else None,
        "tree": args.expected_tree.lower() if args.expected_tree else None,
        "sha256": args.expected_sha256.lower() if args.expected_sha256 else None,
        "bytes": args.expected_bytes,
    }
    expected = {key: value for key, value in raw_expected.items() if value is not None}
    try:
        record = json.loads(args.record.read_bytes())
        acceptance_pins = (args.sender_log, args.expected_scope, args.expected_mechanism)
        if any(pin is not None for pin in acceptance_pins):
            if not all(acceptance_pins):
                raise ValueError("provide --sender-log, --expected-scope and --expected-mechanism together")
            result = check_acceptance(record, json.loads(args.sender_log.read_bytes()),
                                      args.expected_scope, args.expected_mechanism, args.local, expected)
        else:
            result = check(record, args.local, expected, args.require_complete)
        print(json.dumps(result, indent=2))
    except (ValueError, KeyError, AttributeError, TypeError, OSError, json.JSONDecodeError) as error:
        parser.error(str(error))
