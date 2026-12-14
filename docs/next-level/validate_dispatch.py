#!/usr/bin/env python3
"""Validate docs/next-level/dispatch.json.

Checks:
- unique IDs;
- requires reference known cards, with no cycles;
- tiers, reviews, CR values and milestones are known;
- no card depends on a card in a later milestone;
- each packet file exists and has a "## <ID> —" heading;
- astra-reviewed RT or DSP cards are not left with a flash review where the
  packet says Astra review.

Usage: python3 docs/next-level/validate_dispatch.py [--summary]
Exit 0 when valid, 1 otherwise.
"""
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
TIERS = {"flash", "astra", "integrator"}
CRS = {"none", "preapproved", "owner"}
ORDER = {"NL1": 1, "NL2": 2, "NL3": 3}


def main() -> int:
    board = json.loads((HERE / "dispatch.json").read_text(encoding="utf-8"))
    cards = board["cards"]
    errors = []
    by_id = {}
    for card in cards:
        if card["id"] in by_id:
            errors.append(f"duplicate id {card['id']}")
        by_id[card["id"]] = card

    headings = {}
    for card in cards:
        cid = card["id"]
        if card["tier"] not in TIERS:
            errors.append(f"{cid}: unknown tier {card['tier']}")
        if card["review"] not in TIERS:
            errors.append(f"{cid}: unknown review {card['review']}")
        if card["cr"] not in CRS:
            errors.append(f"{cid}: unknown cr {card['cr']}")
        if card["milestone"] not in ORDER and card["milestone"] != "all":
            errors.append(f"{cid}: unknown milestone {card['milestone']}")
        if not card["owns"]:
            errors.append(f"{cid}: owns is empty")
        packet = HERE / card["packet"]
        if not packet.is_file():
            errors.append(f"{cid}: packet {card['packet']} missing")
        else:
            text = headings.setdefault(card["packet"], packet.read_text(encoding="utf-8"))
            if not re.search(rf"^## {re.escape(cid)} — ", text, re.MULTILINE):
                errors.append(f"{cid}: no '## {cid} — ' heading in {card['packet']}")
            match = re.search(rf"^## {re.escape(cid)} — [^\n]*", text, re.MULTILINE)
            if match and "Astra review" in match.group(0) and card["review"] != "astra":
                errors.append(f"{cid}: packet asks for Astra review, board says {card['review']}")
        for req in card["requires"]:
            if req not in by_id:
                errors.append(f"{cid}: requires unknown {req}")
                continue
            mine, theirs = card["milestone"], by_id[req]["milestone"]
            if mine in ORDER and theirs in ORDER and ORDER[theirs] > ORDER[mine]:
                errors.append(f"{cid} ({mine}) requires {req} from later milestone {theirs}")

    # Cycle detection.
    state = {}

    def visit(cid, path):
        if state.get(cid) == 1:
            errors.append("cycle: " + " -> ".join(path + [cid]))
            return
        if state.get(cid) == 2 or cid not in by_id:
            return
        state[cid] = 1
        for req in by_id[cid]["requires"]:
            visit(req, path + [cid])
        state[cid] = 2

    for cid in by_id:
        visit(cid, [])

    for cid in board.get("first_dispatch", []):
        if cid not in by_id:
            errors.append(f"first_dispatch: unknown {cid}")
        elif by_id[cid]["requires"]:
            errors.append(f"first_dispatch: {cid} has prerequisites {by_id[cid]['requires']}")

    if "--summary" in sys.argv:
        from collections import Counter

        print(f"{len(cards)} cards")
        print("tiers:", dict(Counter(c["tier"] for c in cards)))
        print("milestones:", dict(Counter(c["milestone"] for c in cards)))
    for e in errors:
        print("ERROR:", e)
    if not errors:
        print("dispatch.json OK")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
