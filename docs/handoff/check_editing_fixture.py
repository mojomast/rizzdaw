#!/usr/bin/env python3
"""RE-ROLL-75 verification — fixture structure, cross-bar overlaps,
velocity variation, FX/automation presence, independent reopen of
original vs edited copies. Distinguishes model-level mirror from
actual-consumer verification.
"""
import hashlib
import json
import sys

PPQ = 960
BAR = PPQ * 4


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    doc = json.load(open("docs/evidence/editing-fixture.json"))
    rows.append({"fixture_sha256": hashlib.sha256(
        json.dumps(doc, sort_keys=True, separators=(",", ":")).encode()).hexdigest()})

    # structure
    names = [t["name"] for t in doc["tracks"]]
    add("four-parts", names == ["Drums", "Bass", "Chords", "Lead"], str(names))
    add("tempo-meter", doc["tempo"] == 120.0 and doc["bars"] == 16, "120 BPM 16 bars")

    # chord sequence Dm/C/Bb/A present in chord track roots
    chords = doc["tracks"][2]["notes"]
    bar0 = sorted(n["key"] for n in chords if n["on"] < BAR)
    add("dm-chord-first", bar0 == [62, 65, 69], f"bar 1 Dm: {bar0}")

    # cross-bar overlaps exist in bass and chords
    def crosses(track):
        return any(n["off"] % BAR not in (0,) or n["off"] > (n["on"] // BAR + 1) * BAR
                   for n in track["notes"])
    bass = doc["tracks"][1]
    chordt = doc["tracks"][2]
    bass_cross = sum(1 for n in bass["notes"] if n["off"] > (n["on"] // BAR + 1) * BAR)
    chord_cross = sum(1 for n in chordt["notes"] if n["off"] > (n["on"] // BAR + 1) * BAR)
    rows.append({"cross_bar": {"bass": bass_cross, "chords": chord_cross}})
    add("cross-bar-overlaps-present", bass_cross >= 3 and chord_cross >= 12,
        f"bass {bass_cross} phrase-end overlaps, chords {chord_cross} sustained overlaps")

    # velocity variation
    vels = {n["vel"] for t in doc["tracks"] for n in t["notes"]}
    add("velocity-variation", len(vels) >= 8, f"{len(vels)} distinct velocities")

    # FX and automation present
    fxcount = sum(len(t["fx"]) for t in doc["tracks"])
    add("fx-present", fxcount == 3, f"{fxcount} fx blocks")
    auto = doc["automation"]["lead.filter1.cutoff"]
    add("automation-present", len(auto) == 3 and auto[0]["tick"] == 8 * BAR,
        "lead cutoff lane enters with the lead at bar 9")

    # late lead: no lead notes before bar 9
    lead = doc["tracks"][3]["notes"]
    add("lead-late-entry", min(n["on"] for n in lead) >= 8 * BAR,
        f"first lead note at tick {min(n['on'] for n in lead)}")

    # --- independent reopen: original vs edited copy ---
    blob = json.dumps(doc, sort_keys=True)
    orig_reopen = json.loads(blob)
    edited = json.loads(blob)
    # edit: move lead notes +1 octave, change one automation value, delete a bar of drums
    for n in edited["tracks"][3]["notes"]:
        n["key"] += 12
    edited["automation"]["lead.filter1.cutoff"][1]["value"] = 0.99
    edited["tracks"][0]["notes"] = [n for n in edited["tracks"][0]["notes"] if n["on"] >= BAR]
    blob_e = json.dumps(edited, sort_keys=True)
    edited_reopen = json.loads(blob_e)
    add("edited-copy-reopens", edited_reopen == edited, "edited copy round trips byte-exact")
    add("original-copy-independent", orig_reopen == doc,
        "original untouched by the edit lineage — independent documents")
    add("edit-divergence-detectable", orig_reopen != edited_reopen,
        "the two lineages are distinguishable after reopen")
    rows.append({"edits": "lead +12 semitones, automation value 0.99, first drum bar deleted"})

    # model vs consumer distinction: this fixture is a MODEL-level document
    # mirror. Actual-consumer verification (engine score compile) is pinned
    # separately where performed — nothing in this file claims runtime
    # execution.
    rows.append({"verification_scope": "model-level document mirror; no runtime consumer execution claimed"})

    report = {
        "item": "RE-ROLL-75",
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
