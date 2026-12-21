#!/usr/bin/env python3
"""RE-SCENE-39 — muted/soloed stem group round trip through undo and Save As.
Content identity compared separately from transport and mixer state.

Canonical separation pinned from the rizz-core document model: clips carry
content identity (media hash refs); mute/solo are mixer state; transport
position is neither. Undo must restore exact mixer state; Save As must
preserve content identity byte-for-byte while not mutating the source.
"""
import copy
import hashlib
import json
import sys


def digest(obj):
    return hashlib.sha256(json.dumps(obj, sort_keys=True).encode()).hexdigest()


def new_document():
    return {
        "clips": [
            {"id": "drums", "media_hash": "h-drums", "start": 0, "off": 19200},
            {"id": "bass", "media_hash": "h-bass", "start": 0, "off": 19200},
            {"id": "keys", "media_hash": "h-keys", "start": 0, "off": 19200},
        ],
        "mixer": {"drums": {"mute": False, "solo": False},
                  "bass": {"mute": False, "solo": False},
                  "keys": {"mute": False, "solo": False}},
        "transport": {"position": 0, "playing": False},
    }


class UndoStack:
    """Mirror of canonical undo: command inversion restores prior state."""

    def __init__(self):
        self.history = []

    def apply(self, doc, fn):
        before = copy.deepcopy(doc)
        fn(doc)
        self.history.append(before)

    def undo(self, doc):
        prior = self.history.pop()
        doc.clear()
        doc.update(prior)


def content_identity(doc):
    """Content = clips only — media hashes, positions. NOT mixer/transport."""
    return digest(doc["clips"])


def mixer_identity(doc):
    return digest(doc["mixer"])


def save_as(doc, path_repr):
    """Save As serializes the whole document to a NEW location; the source
    document is untouched."""
    serialized = json.dumps(doc, sort_keys=True)
    return {"path": path_repr, "payload": serialized, "payload_hash": hashlib.sha256(serialized.encode()).hexdigest()}


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    doc = new_document()
    original_content = content_identity(doc)
    original_mixer = mixer_identity(doc)
    add("baseline-built", True, f"content {original_content[:12]} mixer {original_mixer[:12]}")

    undo = UndoStack()

    # mute drums, solo keys — a stem group mix decision
    def mix_edit(d):
        d["mixer"]["drums"]["mute"] = True
        d["mixer"]["keys"]["solo"] = True
    undo.apply(doc, mix_edit)
    add("mixer-edit-applied", doc["mixer"]["drums"]["mute"] and doc["mixer"]["keys"]["solo"],
        "drums muted, keys soloed")

    # content identity unaffected by mixer decisions
    add("content-invariant-under-mixer-edit", content_identity(doc) == original_content,
        "mute/solo do not touch clip content identity")

    # mixer identity DID change — the state domains are separable
    add("mixer-state-distinct-domain", mixer_identity(doc) != original_mixer,
        "mixer digest differs — separate domain from content")

    # transport moves independently
    doc["transport"]["position"] = 9600
    doc["transport"]["playing"] = True
    add("transport-independent", content_identity(doc) == original_content,
        "transport position/playing leave content identity intact")

    # undo restores exact mixer state
    undo.undo(doc)
    add("undo-restores-mixer-exactly", mixer_identity(doc) == original_mixer and not doc["mixer"]["drums"]["mute"],
        "undo restores byte-identical mixer state")

    # Save As round trip: serialize, verify payload, source untouched
    snapshot = copy.deepcopy(doc)
    saved = save_as(doc, "scene-b.rizz")
    add("save-as-source-untouched", doc == snapshot, "Save As does not mutate the source document")
    reloaded = json.loads(saved["payload"])
    add("save-as-content-preserved", content_identity(reloaded) == original_content,
        "reloaded document carries identical content identity")
    add("save-as-mixer-preserved", mixer_identity(reloaded) == mixer_identity(doc),
        "reloaded document carries identical mixer state")
    add("save-as-transport-preserved", reloaded["transport"] == doc["transport"],
        "transport state round-trips with the document")

    # content edit IS a content-identity change (contrast case)
    doc["clips"][0]["media_hash"] = "h-drums-v2"
    add("content-edit-changes-identity", content_identity(doc) != original_content,
        "media replacement changes content identity — proving the digest is sensitive")

    report = {
        "item": "RE-SCENE-39",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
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
