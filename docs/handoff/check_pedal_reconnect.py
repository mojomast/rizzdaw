#!/usr/bin/env python3
"""RE-PEDAL-79 — port disconnect/reconnect with sustain down, matching
keys on two channels, re-press after reconnect. Exact release ownership,
no residual notes.
"""
import json
import sys


class Synth:
    """Mirror of canonical voice ownership: voices keyed by (channel,key);
    sustain pedal holds release; disconnect flushes ALL voices with a
    documented owner."""

    def __init__(self):
        self.voices = {}   # (ch,key) -> {"state": "attack"|"held"|"released-pending"}
        self.sustain = False
        self.log = []

    def note_on(self, ch, key):
        self.voices[(ch, key)] = {"state": "attack"}
        self.log.append(("on", ch, key))

    def note_off(self, ch, key):
        v = self.voices.get((ch, key))
        if v is None:
            return
        if self.sustain:
            v["state"] = "held"
            self.log.append(("held", ch, key))
        else:
            del self.voices[(ch, key)]
            self.log.append(("off", ch, key))

    def pedal(self, down):
        self.sustain = down
        if not down:
            for k in [k for k, v in self.voices.items() if v["state"] == "held"]:
                del self.voices[k]
                self.log.append(("off", k[0], k[1]))

    def disconnect(self):
        """Port loss: every voice is released by the DISCONNECT owner —
        not by later pedal or key events. Returns ownership record."""
        owned = []
        for k in sorted(self.voices):
            owned.append(("disconnect-release", k[0], k[1], self.voices[k]["state"]))
            self.log.append(("off", k[0], k[1]))
        self.voices.clear()
        self.sustain = False
        return owned


def main():
    checks = []
    rows = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    s = Synth()
    # matching keys on two channels — same key number, distinct ownership
    s.note_on(0, 60)
    s.note_on(1, 60)
    s.pedal(True)
    s.note_off(0, 60)
    s.note_off(1, 60)
    add("sustain-holds-both-channels", len(s.voices) == 2 and all(v["state"] == "held" for v in s.voices.values()),
        "both channels held independently by the pedal")

    # disconnect while sustain down — all voices flushed with ownership
    owned = s.disconnect()
    rows.append({"disconnect_ownership": owned})
    add("disconnect-flushes-all", len(s.voices) == 0, "zero residual voices after disconnect")
    add("release-ownership-exact",
        all(o[0] == "disconnect-release" for o in owned) and len(owned) == 2,
        f"both releases owned by the disconnect event: {owned}")
    add("held-and-attack-states-recorded",
        all(o[3] == "held" for o in owned), "held state captured at release time")

    # reconnect: re-press the same keys — fresh attacks, no residual state
    s.note_on(0, 60)
    add("repress-after-reconnect-fresh", s.voices.get((0, 60), {}).get("state") == "attack",
        "re-pressed key attacks cleanly — no stuck held state")
    # no phantom: the OTHER channel stays silent
    add("no-residual-notes", (1, 60) not in s.voices,
        "channel 1 has no residual note — reconnect never resurrects voices")
    # release after reconnect behaves normally (no pedal)
    s.note_off(0, 60)
    add("clean-release-after-reconnect", len(s.voices) == 0,
        "normal release path intact after the cycle")
    rows.append({"event_log": [list(e) for e in s.log]})

    report = {
        "item": "RE-PEDAL-79",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a"},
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
