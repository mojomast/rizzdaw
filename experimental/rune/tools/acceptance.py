"""Scripted acceptance suite for Rune Studio on Windows.

Drives the studio binary with the framework's --script automation and asserts
against semantic tree snapshots (--tree/--tree-at). Each scenario is
self-contained: input events, capture times, and tree expectations.

Usage:
    python experimental/rune/tools/acceptance.py [--studio PATH] [--only NAME] [--layout auto|legacy|experimental]

Scenarios copy Night Market into a fresh temp dir so the examples stay
pristine. Prints PASS/FAIL per scenario and exits nonzero on any failure.
The suite is deterministic: document UUIDs are content-addressed, so semantic
element keys (clips, mixer strips, piano-roll cells) are stable across runs.
"""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[3]
NIGHT_MARKET = ROOT / "examples" / "night-market"
PROJECT = "Night Market.rizz.json"

# Lanterns, the first Night Market track (stable content-addressed id).
LANTERNS = "19634d18-c61d-5a87-b144-988c6e5e710e"
# Lantern call's piano-roll cells (stable content-addressed clip id).
LANTERN_CALL = "4ea1aa12-3cbc-5e13-a87c-ecbfb715d3de"
CELL_60_0 = f"notes-cell-{LANTERN_CALL}-60-0"
CELL_60_240 = f"notes-cell-{LANTERN_CALL}-60-240"
CELL_61_0 = f"notes-cell-{LANTERN_CALL}-61-0"
CELL_62_0 = f"notes-cell-{LANTERN_CALL}-62-0"


def copy_project(dst):
    for f in NIGHT_MARKET.iterdir():
        if f.is_file():
            shutil.copy(f, dst)
    return dst / PROJECT


# Stage indices refer to --tree-at capture order; -1 is the final --tree.
# Legacy expectations are retained verbatim for non-unified-window builds.
LEGACY_SCENARIOS = {
    "page-routes": {
        "events": [
            {"t": 1.0, "type": "key", "name": "2", "cmd": True},
            {"t": 1.5, "type": "key", "name": "9", "cmd": True},
            {"t": 2.0, "type": "key", "name": "1", "cmd": True},
            {"t": 2.5, "type": "mark", "name": "done"},
        ],
        "tree_at": "1.4,1.9",
        "checks": [
            {"stage": 0, "present": ["Mixer"]},
            {"stage": 1, "present": ["Mix Map", "Final Mix", "SOURCE"]},
            {"stage": -1, "present": ["Arrange", "TRACKS"]},
        ],
    },
    "edit-undo": {
        "events": [
            {"t": 1.0, "type": "key", "name": "Right"},
            {"t": 1.3, "type": "key", "name": "d", "cmd": True},
            {"t": 1.7, "type": "key", "name": "z", "cmd": True},
            {"t": 2.1, "type": "mark", "name": "done"},
        ],
        "tree_at": "1.6",
        "checks": [
            {"stage": 0, "present": ["71 clips"]},
            {"stage": -1, "present": ["70 clips"]},
        ],
    },
    "mixer-fader-mute": {
        "events": [
            {"t": 1.0, "type": "key", "name": "2", "cmd": True},
            {"t": 1.5, "type": "drag", "key": f"mix-volume-{LANTERNS}", "dx": 0, "dy": 60, "dur": 0.4, "wait_s": 8},
            {"t": 2.3, "type": "tap", "key": f"mix-mute-{LANTERNS}"},
            {"t": 2.8, "type": "key", "name": "z", "cmd": True},
            {"t": 3.1, "type": "key", "name": "z", "cmd": True},
            {"t": 3.5, "type": "mark", "name": "done"},
        ],
        "tree_at": "2.2,2.7",
        "checks": [
            {"stage": 0, "absent": ["Edit Lanterns volume: -1.00 dB"]},
            {"stage": 1, "present": ["Currently on"]},
            {"stage": -1, "present": ["Edit Lanterns volume: -1.00 dB"]},
        ],
    },
    "midi-add-note": {
        "events": [
            {"t": 1.0, "type": "key", "name": "5", "cmd": True},
            {"t": 1.6, "type": "tap", "key": CELL_60_0, "wait_s": 8},
            {"t": 2.2, "type": "key", "name": "z", "cmd": True},
            {"t": 2.6, "type": "mark", "name": "done"},
        ],
        "tree_at": "2.0",
        "checks": [
            {"stage": 0, "count": [("Add note", 372)]},
            {"stage": -1, "count": [("Add note", 374)]},
        ],
    },
    "split-at-playhead": {
        # First light spans ticks 0..15360; bar-2 (zero-indexed) seeks to
        # tick 7680, strictly inside. Await-then-tap gates handle project
        # load; the split runs through the Edit page's keyed dock button to
        # avoid plain-text key focus ambiguity. Fragment labels prove the
        # split geometry exactly. Retried: tap hit-testing against a
        # loading/animating layout is occasionally timing-sensitive in the
        # harness (the product route itself is verified; invalid attempts
        # correctly surface "split must be inside the clip").
        "retry": 3,
        "events": [
            {"t": 2.0, "type": "tap", "key": "bar-2", "wait_s": 10},
            {"t": 2.5, "type": "tap", "key": "clip-ce90f858-23c2-5a88-9f5f-079d8995e21f", "wait_s": 10},
            {"t": 3.0, "type": "key", "name": "4", "cmd": True},
            {"t": 3.5, "type": "tap", "key": "split", "wait_s": 10},
            {"t": 4.5, "type": "key", "name": "1", "cmd": True},
            {"t": 5.0, "type": "mark", "name": "done"},
        ],
        "at": "mark:done+0.5",
        "checks": [
            {"stage": -1, "present": ["First light, bar 3.00, 2.00 bars"]},
        ],
    },
    "copy-paste": {
        "events": [
            {"t": 1.0, "type": "key", "name": "Right"},
            {"t": 1.3, "type": "key", "name": "c", "cmd": True},
            {"t": 1.6, "type": "key", "name": "v", "cmd": True},
            {"t": 2.0, "type": "mark", "name": "done"},
        ],
        "checks": [
            {"stage": -1, "present": ["71 clips"]},
        ],
    },
    "transport-space": {
        # Space only queues a transport command; s.playing flips when the
        # null-audio thread next publishes telemetry (a 10.7 ms wall-clock
        # period). Virtual-time frames are unpaced, so a fast release build
        # can finish the post-Space frames before a single audio callback
        # lands — realtime pacing synchronizes the harness with the audio
        # thread instead of racing it.
        "realtime": True,
        "events": [
            {"t": 1.0, "type": "key", "name": " "},
            {"t": 1.6, "type": "mark", "name": "done"},
        ],
        "checks": [
            {"stage": -1, "present": ["Pause"]},
        ],
    },
    "command-palette": {
        "events": [
            {"t": 1.0, "type": "key", "name": "k", "cmd": True},
            {"t": 1.6, "type": "mark", "name": "done"},
        ],
        "checks": [
            {"stage": -1, "present": ["command", "Search"]},
        ],
    },
}

# Unified-window experimental expectations. The legacy dictionaries above are
# intentionally left intact; the experimental entries replace only the two stale
# oracle probes and add negative controls that prove the replacement probes are
# view-, cell-, and undo-specific.
EXPERIMENTAL_SCENARIOS = dict(LEGACY_SCENARIOS)
EXPERIMENTAL_SCENARIOS["page-routes"] = {
    "events": [
        {"t": 1.0, "type": "key", "name": "2", "cmd": True},
        {"t": 1.5, "type": "key", "name": "9", "cmd": True},
        {"t": 2.0, "type": "key", "name": "1", "cmd": True},
        {"t": 2.5, "type": "mark", "name": "done"},
    ],
    "tree_at": "1.4,1.9",
    "checks": [
        {
            "stage": 0,
            "nodes": [
                {"key": "view-title", "role": "label", "name": "Arrange"},
                {"key": f"mix-volume-{LANTERNS}", "role": "slider", "name_contains": ["Lanterns volume"]},
            ],
            "nodes_absent": [
                {"key": "route-final"},
                {"key_prefix": "route-node-", "name_contains": ["TRACK"]},
            ],
        },
        {
            "stage": 1,
            "nodes": [
                {"key": "view-title", "role": "label", "name": "Mix Map"},
                {"key": "route-final", "role": "group", "name_contains": ["Final Mix", "MASTER"]},
                {"key_prefix": "route-node-", "role": "button", "name_contains": ["TRACK"], "count": 7},
                {"key_prefix": "route-link-", "name_contains": ["Output → Final Mix"], "min_count": 1},
                {"key": "route-connections", "count": 1},
            ],
        },
        {
            "stage": -1,
            "nodes": [
                {"key": "view-title", "role": "label", "name": "Arrange"},
                {"key": "arrangement", "role": "list-box", "states": ["focused"]},
                {"key_prefix": "clip-", "role": "list-box-option", "count": 70},
                {"key_prefix": "track-", "role": "button", "count": 9},
            ],
        },
    ],
}
EXPERIMENTAL_SCENARIOS["midi-add-note"] = {
    "events": [
        {"t": 1.0, "type": "key", "name": "5", "cmd": True},
        {"t": 1.6, "type": "tap", "key": CELL_60_0, "wait_s": 8},
        {"t": 2.2, "type": "key", "name": "z", "cmd": True},
        {"t": 2.6, "type": "mark", "name": "done"},
    ],
    "tree_at": "1.4,2.0",
    "checks": [
        {
            "stage": 0,
            "nodes": [
                {"key": "view-title", "role": "label", "name": "MIDI notes"},
                {"key": CELL_60_0, "role": "grid-cell", "name_contains": ["C4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_60_240, "role": "grid-cell", "name_contains": ["C4 · cell tick 240", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_61_0, "role": "grid-cell", "name_contains": ["C#4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_62_0, "role": "grid-cell", "name_contains": ["D4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
            ],
        },
        {
            "stage": 1,
            "nodes": [
                {"key": CELL_60_0, "role": "grid-cell", "name_contains": ["C4 · cell tick 0", "Attack tick 0", "240 ticks", "velocity 96"], "states": ["selected"]},
                {"key": CELL_60_240, "role": "grid-cell", "name_contains": ["C4 · cell tick 240", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_61_0, "role": "grid-cell", "name_contains": ["C#4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_62_0, "role": "grid-cell", "name_contains": ["D4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
                {"key_prefix": f"notes-cell-{LANTERN_CALL}-", "role": "grid-cell", "name_contains": ["Attack tick 0", "240 ticks", "velocity 96"], "count": 1},
            ],
        },
        {
            "stage": -1,
            "nodes": [
                {"key": CELL_60_0, "role": "grid-cell", "name_contains": ["C4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_60_240, "role": "grid-cell", "name_contains": ["C4 · cell tick 240", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_61_0, "role": "grid-cell", "name_contains": ["C#4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_62_0, "role": "grid-cell", "name_contains": ["D4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
            ],
            "nodes_absent": [
                {"key_prefix": f"notes-cell-{LANTERN_CALL}-", "name_contains": ["Attack tick 0"]},
            ],
        },
    ],
}
EXPERIMENTAL_SCENARIOS["page-routes-negative-wrong-view"] = {
    "events": [
        {"t": 1.0, "type": "key", "name": "2", "cmd": True},
        {"t": 1.5, "type": "mark", "name": "done"},
    ],
    "checks": [
        {
            "stage": -1,
            "nodes": [
                {"key": f"mix-volume-{LANTERNS}", "role": "slider", "name_contains": ["Lanterns volume"]},
            ],
            "nodes_absent": [
                {"key": "route-final"},
                {"key_prefix": "route-node-", "name_contains": ["TRACK"]},
            ],
        },
    ],
}
EXPERIMENTAL_SCENARIOS["midi-add-note-negative-wrong-cell"] = {
    "events": [
        {"t": 1.0, "type": "key", "name": "5", "cmd": True},
        {"t": 1.6, "type": "tap", "key": CELL_61_0, "wait_s": 8},
        {"t": 2.2, "type": "mark", "name": "done"},
    ],
    "checks": [
        {
            "stage": -1,
            "nodes": [
                {"key": CELL_60_0, "role": "grid-cell", "name_contains": ["C4 · cell tick 0", "Add note"], "name_absent": ["Attack tick"]},
                {"key": CELL_61_0, "role": "grid-cell", "name_contains": ["C#4 · cell tick 0", "Attack tick 0", "240 ticks", "velocity 96"]},
                {"key_prefix": f"notes-cell-{LANTERN_CALL}-", "role": "grid-cell", "name_contains": ["Attack tick 0", "240 ticks", "velocity 96"], "count": 1},
            ],
        },
    ],
}
EXPERIMENTAL_SCENARIOS["midi-add-note-negative-undo-withheld"] = {
    "events": [
        {"t": 1.0, "type": "key", "name": "5", "cmd": True},
        {"t": 1.6, "type": "tap", "key": CELL_60_0, "wait_s": 8},
        {"t": 2.2, "type": "mark", "name": "done"},
    ],
    "checks": [
        {
            "stage": -1,
            "nodes": [
                {"key": CELL_60_0, "role": "grid-cell", "name_contains": ["C4 · cell tick 0", "Attack tick 0", "240 ticks", "velocity 96"], "name_absent": ["Add note"]},
                {"key_prefix": f"notes-cell-{LANTERN_CALL}-", "role": "grid-cell", "name_contains": ["Attack tick 0", "240 ticks", "velocity 96"], "count": 1},
            ],
        },
    ],
}

# Backward-compatible name for importers; the CLI selects the layout-specific
# dictionary after probing or reading --layout.
SCENARIOS = LEGACY_SCENARIOS


def capture_scenario(studio, work, scenario):
    proj = copy_project(work)
    script = work / "script.json"
    script.write_text(json.dumps(scenario["events"]), encoding="utf-8")
    tree_base = work / "tree.json"
    cmd = [str(studio)]
    if scenario.get("realtime"):
        cmd.append("--realtime")
    cmd += [
        "--script", str(script),
        "--tree", str(tree_base),
        "--at", scenario.get("at", "mark:done+0.3"),
        "--settle", "--scale", "1", "--size", "1440x900",
    ]
    if scenario.get("tree_at"):
        cmd += ["--tree-at", scenario["tree_at"]]
    env = dict(os.environ, RIZZ_AUDIO="0", RIZZ_PROJECT=str(proj))
    proc = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=240)
    if proc.returncode != 0:
        tail = (proc.stderr or proc.stdout or "")[-400:]
        return None, f"studio exited {proc.returncode}: {tail}"

    trees = {-1: tree_base.read_text(encoding="utf-8")} if tree_base.exists() else {}
    for p in sorted(work.glob("tree.*.json")):
        trees[int(p.name.split(".")[1])] = p.read_text(encoding="utf-8")
    return trees, None


def walk_accessibility(node):
    yield node
    for child in node.get("children", []):
        yield from walk_accessibility(child)


def tree_nodes(text):
    try:
        tree = json.loads(text)
    except json.JSONDecodeError:
        return None
    root = tree.get("accessibility")
    if not isinstance(root, dict):
        return None
    return list(walk_accessibility(root))


def fragments(value):
    if value is None:
        return []
    if isinstance(value, str):
        return [value]
    return list(value)


def node_matches(node, spec):
    key = node.get("key") or ""
    if "key" in spec and key != spec["key"]:
        return False
    if "key_prefix" in spec and not key.startswith(spec["key_prefix"]):
        return False
    if "role" in spec and node.get("role") != spec["role"]:
        return False
    name = node.get("name") or ""
    if "name" in spec and name != spec["name"]:
        return False
    if any(part not in name for part in fragments(spec.get("name_contains"))):
        return False
    if any(part in name for part in fragments(spec.get("name_absent"))):
        return False
    states = set(node.get("states") or [])
    if any(state not in states for state in fragments(spec.get("states"))):
        return False
    if any(state in states for state in fragments(spec.get("states_absent"))):
        return False
    return True


def spec_brief(spec):
    parts = []
    for field in ("key", "key_prefix", "role", "name"):
        if field in spec:
            parts.append(f"{field}={spec[field]!r}")
    if "name_contains" in spec:
        parts.append(f"contains={spec['name_contains']!r}")
    return ", ".join(parts) or repr(spec)


def check_node_spec(nodes, spec):
    matches = [node for node in nodes if node_matches(node, spec)]
    brief = spec_brief(spec)
    if "count" in spec:
        expect = spec["count"]
        if len(matches) != expect:
            return f"{brief}: matched {len(matches)} nodes != {expect}"
    elif "min_count" in spec:
        expect = spec["min_count"]
        if len(matches) < expect:
            return f"{brief}: matched {len(matches)} nodes < {expect}"
    elif len(matches) != 1:
        return f"{brief}: matched {len(matches)} nodes != 1"
    return None


def validate_scenario(scenario, trees):
    fails = []
    nodes_by_stage = {}
    for check in scenario["checks"]:
        text = trees.get(check["stage"])
        if text is None:
            fails.append(f"stage {check['stage']}: no tree captured")
            continue
        for probe in check.get("present", []):
            if probe not in text:
                fails.append(f"stage {check['stage']}: missing {probe!r}")
        for probe in check.get("absent", []):
            if probe in text:
                fails.append(f"stage {check['stage']}: unexpected {probe!r}")
        for pattern, expect in check.get("count", []):
            got = len(re.findall(pattern, text))
            if got != expect:
                fails.append(f"stage {check['stage']}: /{pattern}/ count {got} != {expect}")

        if "nodes" not in check and "nodes_absent" not in check:
            continue
        stage = check["stage"]
        if stage not in nodes_by_stage:
            nodes_by_stage[stage] = tree_nodes(text)
        nodes = nodes_by_stage[stage]
        if nodes is None:
            fails.append(f"stage {stage}: tree JSON has no accessibility tree")
            continue
        for spec in check.get("nodes", []):
            failure = check_node_spec(nodes, spec)
            if failure:
                fails.append(f"stage {stage}: {failure}")
        for spec in check.get("nodes_absent", []):
            matches = [node for node in nodes if node_matches(node, spec)]
            if matches:
                fails.append(f"stage {stage}: negative control {spec_brief(spec)} matched {len(matches)} nodes")
    return fails


def run_scenario(studio, work, scenario):
    trees, error = capture_scenario(studio, work, scenario)
    if error:
        return False, error
    fails = validate_scenario(scenario, trees)
    return (not fails), "; ".join(fails)


def detect_layout(studio):
    probe = {
        "events": [
            {"t": 1.0, "type": "key", "name": "9", "cmd": True},
            {"t": 1.5, "type": "mark", "name": "done"},
        ],
    }
    with tempfile.TemporaryDirectory(prefix="rune-accept-layout-") as work:
        trees, error = capture_scenario(studio, Path(work), probe)
    if error:
        return None, error
    final = trees.get(-1, "")
    if '"key": "route-final"' in final and '"name": "Mix Map"' in final:
        return "experimental", None
    return "legacy", None


def main():
    ap = argparse.ArgumentParser()
    default_studio = ROOT / "experimental" / "rune" / "target" / "release" / "studio.exe"
    ap.add_argument("--studio", default=str(default_studio))
    ap.add_argument("--only")
    ap.add_argument("--layout", choices=["auto", "legacy", "experimental"], default="auto")
    args = ap.parse_args()
    studio = Path(args.studio)
    if not studio.exists():
        print(f"studio binary missing: {studio}")
        return 2

    layout = args.layout
    if layout == "auto":
        layout, error = detect_layout(studio)
        if layout is None:
            print(f"layout probe failed: {error}")
            return 2
        print(f"layout: {layout} (auto)")
    else:
        print(f"layout: {layout}")
    scenarios = EXPERIMENTAL_SCENARIOS if layout == "experimental" else LEGACY_SCENARIOS

    failures = 0
    for name, scenario in scenarios.items():
        if args.only and name != args.only:
            continue
        attempts = scenario.get("retry", 1)
        ok, detail = False, ""
        for attempt in range(attempts):
            with tempfile.TemporaryDirectory(prefix="rune-accept-") as work:
                ok, detail = run_scenario(studio, Path(work), scenario)
            if ok:
                break
        note = detail if not ok else (f"(attempt {attempt + 1})" if attempt else "")
        print(("PASS" if ok else "FAIL"), name, note)
        failures += 0 if ok else 1
    print(f"{len(scenarios) - failures}/{len(scenarios)} scenarios pass" if not args.only else "")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
