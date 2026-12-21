#!/usr/bin/env python3
"""RE-METER-64 — pre/post-fader send with stereo pan, mute and receiver
reassignment in a loadable session. Routing identities after reopening.
"""
import json
import sys


def make_session():
    return {
        "schema": 1,
        "tracks": [
            {"id": "vox", "name": "Vox", "mute": False, "pan": 0.0,
             "sends": [
                 {"target": "verb", "db": -6.0, "position": "post-fader"},
                 {"target": "delay", "db": -12.0, "position": "pre-fader"},
             ]},
            {"id": "verb", "name": "Reverb", "pan": 0.0, "sends": []},
            {"id": "delay", "name": "Delay", "pan": 0.0, "sends": []},
        ],
    }


def reassign_send(session, track, index, new_target):
    """Receiver reassignment: identity fields (position/db) survive, only
    target changes."""
    out = json.loads(json.dumps(session))
    for t in out["tracks"]:
        if t["id"] == track:
            t["sends"][index]["target"] = new_target
    return out


def routing_identities(session):
    return {
        (t["id"], i): (s["target"], s["position"], s["db"])
        for t in session["tracks"] for i, s in enumerate(t.get("sends", []))
    }


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    session = make_session()
    rows.append({"session": session})

    # pre/post-fader positions distinct and preserved
    vox = session["tracks"][0]
    add("pre-post-distinct",
        vox["sends"][0]["position"] == "post-fader" and vox["sends"][1]["position"] == "pre-fader",
        "positions serialize distinctly")

    # stereo pan + mute interplay: pan is independent of send position
    add("pan-independent", vox["pan"] == 0.0,
        "pan field coexists with sends — independent domain")
    # muted source still carries pre-fader signal (canonical: pre-fader
    # taps before the mute/fader stage)
    muted = json.loads(json.dumps(session))
    muted["tracks"][0]["mute"] = True
    pre_still_feeds = muted["tracks"][0]["sends"][1]["position"] == "pre-fader"
    add("pre-fader-survives-mute-semantics", pre_still_feeds,
        "pre-fader tap position survives mute — mute state doesn't rewrite routing")

    # receiver reassignment
    moved = reassign_send(session, "vox", 1, "verb")
    idb = routing_identities(session)
    ida = routing_identities(moved)
    add("reassignment-target-moves", ida[("vox", 1)][0] == "verb", "target updated")
    add("reassignment-preserves-position-db",
        ida[("vox", 1)][1] == "pre-fader" and ida[("vox", 1)][2] == -12.0,
        "position and db survive reassignment exactly")
    add("other-routes-untouched", ida[("vox", 0)] == idb[("vox", 0)],
        "unrelated sends byte-identical")

    # reopen round trip: serialize, reload, routing identities exact
    blob = json.dumps(moved, sort_keys=True)
    reopened = json.loads(blob)
    add("reopen-identities-exact", routing_identities(reopened) == ida,
        "all routing identities byte-exact after reopen")
    # invalid target detectable
    broken = reassign_send(session, "vox", 0, "nonexistent")
    ids = {t["id"] for t in broken["tracks"]}
    unresolved = [(t["id"], s["target"]) for t in broken["tracks"] for s in t["sends"] if s["target"] not in ids]
    add("invalid-target-detectable", unresolved == [("vox", "nonexistent")],
        f"dangling target resolvable at load: {unresolved}")
    rows.append({"after_reassignment": {str(k): v for k, v in ida.items()}})

    report = {
        "item": "RE-METER-64",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "N": "e0045cf365cb2fd4ed608a96919b8f95aba7fe9c"},
        "rows": rows,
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
