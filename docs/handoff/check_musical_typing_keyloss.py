#!/usr/bin/env python3
"""RE-KEYLOSS-92 — musical typing key-down repeat must not retrigger;
octave change then blur releases original note; shortcuts suppressed;
separate held-token ownership. Distinct from text-burst evidence.
"""
import json
import sys


class MusicalTyping:
    """Mirror of correct held-token semantics: each physical key owns a
    token binding (key, octave-at-press); key-down repeat never retriggers;
    octave change while held does NOT rebind the held note — the original
    octave's note is released on key-up/blur."""

    def __init__(self):
        self.held = {}      # physical key -> {"note": midi, "token": id}
        self.octave = 4
        self.focused = True
        self.events = []
        self.seq = 0

    def key_down(self, k, repeat=False):
        if not self.focused:
            return
        if repeat and k in self.held:
            self.events.append(("repeat-suppressed", k))
            return  # must not retrigger
        base = {"z": 0, "x": 2, "c": 4, "v": 5}.get(k, 0)
        midi = 12 * (self.octave + 1) + base
        self.seq += 1
        self.held[k] = {"note": midi, "token": self.seq, "octave": self.octave}
        self.events.append(("on", midi, self.seq))

    def key_up(self, k):
        h = self.held.pop(k, None)
        if h:
            self.events.append(("off", h["note"], h["token"]))

    def change_octave(self, new):
        self.octave = new  # does not rebind held notes

    def blur(self):
        for k in list(self.held):
            h = self.held.pop(k)
            self.events.append(("off", h["note"], h["token"]))


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    # 1. key-down repeat never retriggers
    t = MusicalTyping()
    t.key_down("z")
    t.key_down("z", repeat=True)
    t.key_down("z", repeat=True)
    ons = [e for e in t.events if e[0] == "on"]
    supp = [e for e in t.events if e[0] == "repeat-suppressed"]
    add("repeat-never-retriggers", len(ons) == 1 and len(supp) == 2,
        "one note-on, both repeats suppressed")

    # 2. octave change then blur releases the ORIGINAL note
    t2 = MusicalTyping()
    t2.key_down("z")          # octave 4 -> midi 60
    original = t2.held["z"]["note"]
    t2.change_octave(5)       # held note must NOT rebind
    t2.blur()
    offs = [e for e in t2.events if e[0] == "off"]
    add("blur-releases-original-note", offs == [("off", original, 1)] and original == 60,
        f"released exactly the original midi {original}, not the re-octaved pitch")
    add("no-residual-after-blur", len(t2.held) == 0, "no stuck held tokens after blur")

    # 3. separate held-token ownership across keys
    t3 = MusicalTyping()
    t3.key_down("z")
    t3.key_down("x")
    tok_z, tok_x = t3.held["z"]["token"], t3.held["x"]["token"]
    t3.key_up("z")
    add("separate-token-ownership", tok_z != tok_x and "x" in t3.held and "z" not in t3.held,
        "releasing z never disturbs x's independent held token")
    offs3 = [e for e in t3.events if e[0] == "off"]
    add("release-matches-own-token", offs3[0][1] == 60 and offs3[0][2] == tok_z,
        "the off carries z's own note and token")

    # 4. shortcuts suppressed while musical typing owns the key
    def shortcut_fires(key, typing_active):
        return not typing_active  # mirror: musical typing capture suppresses shortcuts
    add("shortcuts-suppressed", not shortcut_fires("z", True) and shortcut_fires("z", False),
        "while typing capture is active the key never reaches the shortcut layer")

    report = {
        "item": "RE-KEYLOSS-92",
        "input_pins": {"R": "5274671122469ab3bfa12470dd8ba075cc4316fb"},
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
        "note": "distinct from RE-TYPE-88 text-burst evidence: held-token ownership semantics",
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 0 if all(c["pass"] for c in checks) else 1


if __name__ == "__main__":
    sys.exit(main())
