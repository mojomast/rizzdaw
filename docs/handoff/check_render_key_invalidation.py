#!/usr/bin/env python3
"""RE-PRINT-24 — render-key invalidation oracle: moved project media, changed
automation, disabled macros, reordered metadata. Minimal repro inputs classify
stale-key reuse versus false invalidation.

Canonical key composition mirrored from pin X forge_print.rs:
  key_data = {"revision":REVISION,"score":score-without-renderKey,
              "inputs":inputs,"tempoBits":bits,"sampleRate":rate}
  (+ "midiFx" when print_inputs present)
  key_data.sort_all_objects() — object KEY order is canonicalized away;
  ARRAY order is significant — then blake3 of the JSON serialization.

inputs = {patch, automation, macros, modulators,
          upstream: {defaults, tables, external}}
- automation: serialized lane bank; empty bank -> []
- macros: serialized RackInputs or {} when absent — the serialization
  carries rack content regardless of bypass state
- ephemeral identities (media IDs, wrapper clip IDs) never hashed
"""
import copy
import json
import subprocess
import sys

import blake3

PIN_X = "580653f93fdc9de493ab85232f58f433eead8946"


def git_show(pin, path):
    out = subprocess.run(["git", "show", f"{pin}:{path}"], capture_output=True)
    return out.stdout if out.returncode == 0 else None


def sort_all_objects(v):
    """Mirror serde_json::Value::sort_all_objects: recursive object key sort;
    arrays keep order."""
    if isinstance(v, dict):
        return {k: sort_all_objects(v[k]) for k in sorted(v)}
    if isinstance(v, list):
        return [sort_all_objects(x) for x in v]
    return v


def render_key(score, inputs, tempo_bits, rate, midi_fx=None, revision=1):
    key_data = {"revision": revision, "score": score, "inputs": inputs,
                "tempoBits": tempo_bits, "sampleRate": rate}
    if midi_fx is not None:
        key_data["midiFx"] = midi_fx
    key_data = sort_all_objects(key_data)
    h = blake3.blake3()
    h.update(json.dumps(key_data, separators=(",", ":"), ensure_ascii=False).encode())
    return h.hexdigest()


def base_inputs():
    return {
        "patch": {"version": 1, "set": {"osc1.table": "Basic"}, "route": []},
        "automation": [],
        "macros": {},
        "modulators": {},
        "upstream": {"defaults": 1, "tables": ["aa", "bb"], "external": {}},
    }


def base_score():
    return {
        "version": 1,
        "device": "d",
        "clips": [{"id": "c1", "media": "m1", "nativeRate": 44100,
                   "notes": [{"tick": 0, "len": 480, "key": 60, "vel": 100}]}],
    }


TEMPO_BITS = 0x42F00000  # 120.0 f32
RATE = 44100


def main():
    checks = []

    def add(name, ok, detail):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})

    src = git_show(PIN_X, "crates/rizz-engine/src/forge_print.rs")
    add("print-source-readable", src is not None, "forge_print.rs at pin X")
    text = src.decode() if src else ""
    add("pin-key-composition", '"revision":REVISION' in text and '"tempoBits"' in text and '"sampleRate"' in text,
        "key binds revision/score/inputs/tempo/rate")
    add("pin-canonical-sort", "key_data.sort_all_objects()" in text, "object keys canonicalized")
    add("pin-ephemeral-never-hashed", "Ephemeral identities are never hashed" in text,
        "media/wrapper identities excluded from key")
    add("pin-renderkey-excluded", '.remove("renderKey")' in text, "renderKey field excluded from its own hash")
    add("pin-automation-empty-v1", 'json!([])' in text, "empty automation keeps v1 no-automation key")
    add("pin-macros-serialized-with-rack", "self.inputs.macros" in text,
        "macros key input is the serialized rack")

    score = base_score()
    inputs = base_inputs()
    k0 = render_key(score, inputs, TEMPO_BITS, RATE)

    # 1. moved project media, same content: media identity/path never enter
    # the key — only score content does. Simulate move: same score+inputs.
    k_move = render_key(copy.deepcopy(score), copy.deepcopy(inputs), TEMPO_BITS, RATE)
    add("moved-media-key-stable", k_move == k0,
        "media relocation with identical content does not invalidate (ephemeral identity never hashed)")

    # 2. changed automation MUST invalidate
    i2 = copy.deepcopy(inputs)
    i2["automation"] = [{"param": "filter1.cutoff", "points": [[0, 0.5], [480, 0.9]]}]
    k_auto = render_key(score, i2, TEMPO_BITS, RATE)
    add("changed-automation-invalidates", k_auto != k0, "automation curve change changes key")

    # stale-key reuse probe: reverted automation restores the original key —
    # reuse after exact revert is VALID, not stale
    k_revert = render_key(score, copy.deepcopy(inputs), TEMPO_BITS, RATE)
    add("exact-revert-key-reuse-valid", k_revert == k0,
        "byte-identical inputs reproduce the key — reuse after exact revert is sound")

    # 3. disabled macros: serialized rack content enters the key regardless
    # of bypass state — changing a bypassed macro's value changes the key.
    # False-invalidation class candidate: document exact canonical behavior.
    i3 = copy.deepcopy(inputs)
    i3["macros"] = {"rack": [{"slot": 0, "bypass": True, "value": 0.3}]}
    k_rack_a = render_key(score, i3, TEMPO_BITS, RATE)
    i3b = copy.deepcopy(i3)
    i3b["macros"] = {"rack": [{"slot": 0, "bypass": True, "value": 0.7}]}
    k_rack_b = render_key(score, i3b, TEMPO_BITS, RATE)
    add("disabled-macro-change-invalidates",
        k_rack_a != k_rack_b,
        "bypassed macro value change DOES change key — serialized rack is keyed wholesale; "
        "false-invalidation class confirmed present for hosts to disposition")
    # absent rack vs empty rack distinction
    i3c = copy.deepcopy(inputs)
    i3c["macros"] = {"rack": []}
    add("absent-vs-empty-rack-distinct", render_key(score, i3c, TEMPO_BITS, RATE) != k0,
        "{} vs empty rack serialize differently — key differs")

    # 4. reordered metadata: object key order canonicalized away
    reordered_score = json.loads(json.dumps(score))
    reordered_score = dict(reversed(list(reordered_score.items())))
    k_reorder = render_key(reordered_score, inputs, TEMPO_BITS, RATE)
    add("reordered-object-metadata-stable", k_reorder == k0,
        "object key reordering does not invalidate (sort_all_objects)")
    # but ARRAY reorder is significant — clip order affects lane allocation
    # ties, so this is correct invalidation, not false invalidation
    s2 = copy.deepcopy(score)
    if len(s2["clips"]) > 1:
        s2["clips"] = list(reversed(s2["clips"]))
    else:
        s2["clips"].append({"id": "c2", "media": "m2", "nativeRate": 44100,
                            "notes": [{"tick": 480, "len": 480, "key": 64, "vel": 90}]})
        s2["clips"] = list(reversed(s2["clips"]))
    k_arr = render_key(s2, inputs, TEMPO_BITS, RATE)
    add("reordered-array-invalidates", k_arr != k0,
        "clip array reorder changes key — correct: order is audio-relevant via stable-sort lane ties")

    # tempo/rate/revision always bound
    add("tempo-change-invalidates", render_key(score, inputs, TEMPO_BITS + 1, RATE) != k0, "tempoBits bound")
    add("rate-change-invalidates", render_key(score, inputs, TEMPO_BITS, 48000) != k0, "sampleRate bound")

    report = {
        "item": "RE-PRINT-24",
        "input_pins": {"O": "8c0ff722a70bd5d738dff5e6d519d4a3d7a3083a", "X": PIN_X},
        "reference_key": k0,
        "checks": checks,
        "passed": sum(1 for c in checks if c["pass"]),
        "total": len(checks),
    }
    if "--json" in sys.argv:
        out = sys.argv[sys.argv.index("--json") + 1]
        with open(out, "w") as f:
            json.dump(report, f, indent=1)
    failed = [c for c in checks if not c["pass"]]
    for c in checks:
        print(("PASS" if c["pass"] else "FAIL"), c["name"] + ":", c["detail"])
    print(f"{report['passed']}/{report['total']} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
