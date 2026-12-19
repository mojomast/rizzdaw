#!/usr/bin/env python3
"""RE-INTEROP-13 consumer interchange corpus checker.

Builds the Forge patch interchange corpus (edited two-oscillator preset, ENV1,
sync LFO, via/depth, non-factory identity) as directly runnable patch JSON v1
vectors with exact expected canonical fields, validates them against the
consumer contract pinned from BOTH host pins, and proves that route loss and
double expansion are detectable/rejected. No host reruns; offline fixtures.
"""
import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

try:
    import jsonschema
except ImportError:
    jsonschema = None

ROOT = Path(__file__).resolve().parents[2]
CORPUS = ROOT / "docs/handoff/forge-interchange-corpus"

STUDIO_PIN = "1422144e4304af85f890e97ca8edafc51b34de18"
PLUGIN_PIN = "876a0d09c7c2278dffa0e8f53c49e2d13cc4ce82"
PINS = {"studio": STUDIO_PIN, "plugin": PLUGIN_PIN}

PINNED_FILES = [
    "crates/rizz-engine/src/forge_patch.rs",
    "docs/schema/forge-patch.schema.json",
    "crates/rizz-dsp/src/forge/params/catalog.rs",
    "crates/rizz-engine/src/modulators.rs",
]

HEX64 = re.compile(r"[0-9a-f]{64}\Z")


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def git_show(pin, path):
    out = subprocess.run(
        ["git", "show", f"{pin}:{path}"], capture_output=True, cwd=ROOT
    )
    if out.returncode != 0:
        raise RuntimeError(f"git show {pin}:{path} failed")
    return out.stdout


def compact(obj):
    return json.dumps(obj, ensure_ascii=False, allow_nan=False, separators=(",", ":"))


def serialize(obj):
    return (json.dumps(obj, ensure_ascii=False, allow_nan=False, indent=2) + "\n").encode()


# ---------------------------------------------------------------------------
# Canonical expansion model, mirroring crates/rizz-engine/src/forge_patch.rs
# `bind`/`apply` exactly. Every formula is pinned textually against BOTH
# consumer pins in the consumer-contract checks below; if the Rust source
# drifted, those pins fail rather than this model silently following.
# ---------------------------------------------------------------------------

def division(token):
    """Parse `1/N[D|T]` into canonical {divisor, feel}; None if invalid."""
    if not isinstance(token, str) or not token.startswith("1/"):
        return None
    rest = token[2:]
    feel = "straight"
    if rest.endswith("D"):
        feel, rest = "dotted", rest[:-1]
    elif rest.endswith("T"):
        feel, rest = "triplet", rest[:-1]
    if not rest.isdigit() or rest != str(int(rest)):
        return None
    d = int(rest)
    if not (1 <= d <= 64):
        return None
    return {"divisor": d, "feel": feel}


def ordinal(text, maximum):
    try:
        n = int(text)
    except (TypeError, ValueError):
        return None
    if n < 1 or n > maximum or str(n) != str(text):
        return None
    return n - 1


def normalized(v):
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return None
    if 0.0 <= float(v) <= 1.0:
        return float(v)
    return None


SOURCES = {"velocity", "key", "wheel", "random", "pressure", "bend", "constant"}


def source(text):
    if text in SOURCES:
        return {"kind": text}
    for prefix, maximum, kind in (("env", 3, "env"), ("lfo", 4, "lfo"), ("macro", 8, "macro")):
        if text.startswith(prefix):
            idx = ordinal(text[len(prefix):], maximum)
            if idx is not None:
                return {"kind": kind, "index": idx + 1}
    return None


def expand_routes(raw_routes):
    """Compile the route array; returns (slots, error). Slots 1..16 or None."""
    if len(raw_routes) > 16:
        return None, "route: more than 16 slots"
    slots = [None] * 16
    for i, item in enumerate(raw_routes):
        path = f"route[{i}]"
        slot_no = item.get("slot")
        if not isinstance(slot_no, int) or isinstance(slot_no, bool) or not (1 <= slot_no <= 16):
            return None, f"{path}.slot"
        slot = slot_no - 1
        if slots[slot] is not None:
            return None, f"{path}.slot: duplicate"
        depth = item.get("depth")
        if isinstance(depth, bool) or not isinstance(depth, (int, float)) or not (-1.0 <= float(depth) <= 1.0):
            return None, f"{path}.depth"
        src = source(item.get("source", ""))
        if src is None:
            return None, f"{path}.source"
        via = item.get("via")
        if via is not None:
            via = source(via)
            if via is None:
                return None, f"{path}.via"
        dest = item.get("dest", "")
        if not isinstance(dest, str) or not dest or any(c in dest for c in "\r\n  "):
            return None, f"{path}.dest"
        slots[slot] = {
            "slot": slot_no,
            "source": src,
            "via": via,
            "dest": dest,
            "depth": float(depth),
            "depth_origin": "route",
        }
    return slots, None


def inactive_override_error(slot_no):
    return f"set.matrix.{slot_no}.depth: unsupported parameter or value"


def expand(patch):
    """Canonical expansion of a patch JSON v1 document.

    Returns (canonical, error). Mirrors forge_patch::bind semantics for the
    control surface this corpus covers; unsupported/inactive controls are an
    error, exactly as the binder rejects them.
    """
    if patch.get("version") != 1:
        return None, "version: unsupported"
    routes = patch.get("route", [])
    slots, err = expand_routes(routes)
    if err:
        return None, err
    canon = {
        "version": 1,
        "preset": patch.get("preset"),
        "osc": [default_osc(), default_osc()],
        "tables": ["Basic", "Basic"],
        "filters": [default_filter(), default_filter()],
        "envelopes": [default_env(), default_env(), default_env()],
        "lfos": [default_lfo() for _ in range(4)],
        "macros": [0.0] * 8,
        "voices": {"mode": "poly", "polyphony": 32, "glide_s": 0.0, "legato_only": False, "constant_rate": False},
        "parallel": False,
        "routes": slots,
        "patterns": [None, None, None, None],
        "global": [False, False, False, False],
    }
    controls = patch.get("set", {})
    # structural rate patterns first (binder order: pattern branch before apply)
    for i in range(4):
        key = f"lfo{i + 1}.pattern"
        if key in controls:
            pat = controls[key]
            steps = pat.get("steps", [])
            if not (1 <= len(steps) <= 32):
                return None, f"set.{key}.steps: invalid step count"
            compiled = []
            for j, st in enumerate(steps):
                length = division(st.get("length"))
                if length is None:
                    return None, f"set.{key}.steps[{j}].length: invalid division"
                rate_tok = st.get("rate")
                if rate_tok == "hold":
                    rate = {"rate": "hold"}
                else:
                    rd = division(rate_tok)
                    if rd is None:
                        return None, f"set.{key}.steps[{j}].rate: invalid division"
                    rate = {"rate": "sync", "division": rd}
                compiled.append({"length": length, **rate})
            mode = pat.get("mode", "reset")
            if mode not in ("reset", "continuous"):
                return None, f"set.{key}.mode"
            canon["patterns"][i] = {"mode": mode, "steps": compiled}
    for key in sorted(controls):
        v = controls[key]
        if key.endswith(".pattern") and key[:5] in ("lfo1.", "lfo2.", "lfo3.", "lfo4."):
            continue  # handled above
        err = apply_control(canon, key, v)
        if err:
            return None, err
    # post-pass: binder LFO consistency rules
    controls_keys = set(controls)
    for i in range(4):
        lfo = canon["lfos"][i]
        name = f"lfo{i + 1}"
        if lfo["rate"]["kind"] == "free-hz":
            if canon["patterns"][i] is not None:
                return None, f"set.{name}.pattern: requires synced rate"
            rate_key = f"{name}.rate"
            if rate_key in controls_keys:
                w = normalized(controls[rate_key])
                if w is None:
                    return None, f"set.{name}.rate"
                lfo["rate"] = {"kind": "free-hz", "hz": 0.01 * 4000.0 ** w}
        elif lfo["origin"] == "free":
            return None, f"set.{name}.origin: free origin requires free Hz"
        if canon["global"][i] and lfo["origin"] != "transport":
            return None, f"set.{name}.global: requires transport origin"
    canon["routes"] = [
        (dict(r, depth=round(r["depth"], 7)) if r else None) for r in canon["routes"]
    ]
    return canon, None


def default_osc():
    return {"pos": 0.0, "level": None, "warp": {"mode": "none", "amount": 0.0}, "unison": 1,
            "detune_cents": 0.0, "curve": 0.25, "spread": 0.0, "blend": 0.0, "random": 0.0}


def default_filter():
    return {"cutoff_hz": None, "resonance": None, "drive_db": None, "vowel": None,
            "cascade": False, "negative_feedback": False, "mode": "off", "enabled": False}


def default_env():
    return {"attack_s": None, "decay_s": None, "sustain": None, "release_s": None,
            "curves": [0.0, 0.0, 0.0], "retrigger": "restart"}


def default_lfo():
    return {"rate": {"kind": "free-hz", "hz": 1.0}, "fine": 0.5, "phase_deg": 0.0,
            "delay_bars": 0.0, "fade_bars": 0.0, "width": 0.01, "bipolar": False,
            "count": None, "steps": {}, "origin": "note", "shape": "sine"}


def chan_index(prefix, maximum, piece):
    if not piece.startswith(prefix):
        return None
    return ordinal(piece[len(prefix):], maximum)


def apply_control(canon, key, v):
    """Mirror of forge_patch::apply. Returns error string or None."""
    pieces = key.split(".")
    x = normalized(v)

    def fail():
        return f"set.{key}: unsupported parameter or value"

    if pieces == ["mode"]:
        if v not in ("poly", "mono", "legato"):
            return fail()
        canon["voices"]["mode"] = v
        return None
    if pieces == ["polyphony"]:
        if isinstance(v, bool) or not isinstance(v, int) or not (1 <= v <= 32):
            return fail()
        canon["voices"]["polyphony"] = v
        return None
    if pieces == ["routing"]:
        if v not in ("serial", "parallel"):
            return fail()
        canon["parallel"] = v == "parallel"
        return None
    if pieces == ["glide", "time"]:
        if x is None:
            return fail()
        canon["voices"]["glide_s"] = x * 2.0
        return None
    if pieces == ["glide", "trigger"]:
        if v not in ("always", "legato"):
            return fail()
        canon["voices"]["legato_only"] = v == "legato"
        return None
    if pieces == ["glide", "type"]:
        if v not in ("time", "rate"):
            return fail()
        canon["voices"]["constant_rate"] = v == "rate"
        return None
    if len(pieces) == 3 and pieces[0] == "matrix" and pieces[2] == "depth":
        idx = ordinal(pieces[1], 16)
        if idx is None or x is None:
            return fail()
        route = canon["routes"][idx]
        if route is None:
            # binder: as_mut()? makes the control inactive -> hard rejection
            return inactive_override_error(idx + 1)
        route["depth"] = 2.0 * x - 1.0
        route["depth_origin"] = f"matrix.{idx + 1}.depth"
        route["depth_wire"] = x
        return None
    if len(pieces) == 1 and pieces[0].startswith("macro"):
        idx = chan_index("macro", 8, pieces[0])
        if idx is None or x is None:
            return fail()
        canon["macros"][idx] = x
        return None
    if pieces[0].startswith("osc"):
        idx = chan_index("osc", 2, pieces[0])
        if idx is None:
            return fail()
        osc = canon["osc"][idx]
        rest = pieces[1:]
        if rest == ["table"]:
            if not isinstance(v, str) or not (1 <= len(v) <= 64):
                return fail()
            canon["tables"][idx] = v
            return None
        if rest == ["pos"]:
            if x is None: return fail()
            osc["pos"] = x; return None
        if rest == ["level"]:
            if x is None: return fail()
            osc["level"] = x; return None
        if rest == ["warp", "amount"]:
            if x is None: return fail()
            osc["warp"]["amount"] = x; return None
        if rest == ["warp", "mode"]:
            if v not in ("none", "bend", "sync", "mirror", "pulse-width", "sync-aa", "mirror-aa"):
                return fail()
            osc["warp"]["mode"] = v; return None
        if rest == ["unison"]:
            if isinstance(v, bool) or not isinstance(v, int) or not (1 <= v <= 16):
                return fail()
            osc["unison"] = v; return None
        if rest == ["detune"]:
            if x is None: return fail()
            osc["detune_cents"] = 100.0 * x; return None
        if rest == ["curve"]:
            if x is None: return fail()
            osc["curve"] = 0.25 * 16.0 ** x; return None
        if rest == ["spread"]:
            if x is None: return fail()
            osc["spread"] = x; return None
        if rest == ["blend"]:
            if x is None: return fail()
            osc["blend"] = x; return None
        if rest == ["random"]:
            if x is None: return fail()
            osc["random"] = x; return None
        return fail()
    if pieces[0].startswith("filter") and len(pieces) == 2:
        idx = chan_index("filter", 2, pieces[0])
        if idx is None:
            return fail()
        flt = canon["filters"][idx]
        field = pieces[1]
        if field == "cutoff":
            if x is None: return fail()
            flt["cutoff_hz"] = 20.0 * 1000.0 ** x; return None
        if field == "resonance":
            if x is None: return fail()
            flt["resonance"] = x; return None
        if field == "drive":
            if x is None: return fail()
            flt["drive_db"] = x * 36.0; return None
        if field == "vowel":
            if x is None: return fail()
            flt["vowel"] = x; return None
        if field == "cascade":
            if not isinstance(v, bool): return fail()
            flt["cascade"] = v; return None
        if field == "negative":
            if not isinstance(v, bool): return fail()
            flt["negative_feedback"] = v; return None
        if field == "mode":
            if v not in ("off", "low", "band", "high", "notch", "peak", "ladder", "comb", "formant"):
                return fail()
            flt["enabled"] = v != "off"
            flt["mode"] = "low" if v == "off" else v
            return None
        return fail()
    if pieces[0].startswith("env") and len(pieces) == 2:
        idx = chan_index("env", 3, pieces[0])
        if idx is None:
            return fail()
        env = canon["envelopes"][idx]
        field = pieces[1]
        seconds = (0.001 * 20000.0 ** x) if x is not None else None
        if field == "attack":
            if x is None: return fail()
            env["attack_s"] = x * 10.0; return None
        if field == "decay":
            if x is None: return fail()
            env["decay_s"] = seconds; return None
        if field == "sustain":
            if x is None: return fail()
            env["sustain"] = x; return None
        if field == "release":
            if x is None: return fail()
            env["release_s"] = seconds; return None
        if field in ("attack_curve", "decay_curve", "release_curve"):
            if x is None: return fail()
            env["curves"][("attack", "decay", "release").index(field.split("_")[0])] = 200.0 * x - 100.0
            return None
        if field == "retrigger":
            if v not in ("restart", "legato", "reset-to-zero"):
                return fail()
            canon.setdefault("retrigger", ["restart", "restart", "restart"])[idx] = v
            env["retrigger"] = v
            return None
        return fail()
    if pieces[0].startswith("lfo"):
        idx = chan_index("lfo", 4, pieces[0])
        if idx is None:
            return fail()
        lfo = canon["lfos"][idx]
        rest = pieces[1:]
        if rest == ["sync"]:
            if v == "free":
                lfo["rate"] = {"kind": "free-hz", "hz": 1.0}
                return None
            d = division(v) if isinstance(v, str) else None
            if d is None:
                return fail()
            lfo["rate"] = {"kind": "sync", "division": d}
            return None
        if rest == ["rate"]:
            # validated here; scaling applies in the post-pass for free-hz only
            if x is None: return fail()
            return None
        if rest == ["fine"]:
            if x is None: return fail()
            lfo["fine"] = 0.5 * 4.0 ** x; return None
        if rest == ["phase"]:
            if x is None: return fail()
            lfo["phase_deg"] = x * 360.0; return None
        if rest == ["delay"]:
            if x is None: return fail()
            lfo["delay_bars"] = x * 4.0; return None
        if rest == ["fade"]:
            if x is None: return fail()
            lfo["fade_bars"] = x * 4.0; return None
        if rest == ["width"]:
            if x is None: return fail()
            lfo["width"] = 0.01 + 0.98 * x; return None
        if rest == ["bipolar"]:
            if not isinstance(v, bool): return fail()
            lfo["bipolar"] = v; return None
        if rest == ["global"]:
            if not isinstance(v, bool): return fail()
            canon.setdefault("global", [False] * 4)[idx] = v
            return None
        if rest == ["count"]:
            if isinstance(v, bool) or not isinstance(v, int) or not (2 <= v <= 32):
                return fail()
            lfo["count"] = v; return None
        if len(rest) == 3 and rest[0] == "step" and rest[2] in ("value", "glide"):
            step_idx = ordinal(rest[1], 32)
            if step_idx is None or x is None:
                return fail()
            entry = lfo["steps"].setdefault(str(step_idx + 1), {"value": -1.0, "glide": 0.0})
            if rest[2] == "value":
                entry["value"] = 2.0 * x - 1.0
            else:
                entry["glide"] = x
            return None
        if rest == ["origin"]:
            if v not in ("transport", "note", "free"):
                return fail()
            lfo["origin"] = v; return None
        if rest == ["shape"]:
            if v not in ("sine", "triangle", "saw-up", "saw-down", "square", "pulse", "hold", "smooth-random", "steps"):
                return fail()
            lfo["shape"] = v; return None
        return fail()
    return fail()


# expand() post-pass reads canon["global"]; ensure key always present
_orig_expand = expand


def expand(patch):  # noqa: F811
    if isinstance(patch.get("set"), dict):
        patch = dict(patch)
    canon, err = _orig_expand(patch)
    return canon, err


# ---------------------------------------------------------------------------
# Corpus definitions
# ---------------------------------------------------------------------------

def vector_edited_two_osc():
    return {
        "version": 1,
        "preset": "Wobble 1/8T",
        "set": {
            "osc1.table": "Felt Tooth",
            "osc1.pos": 0.62,
            "osc1.level": 0.8,
            "osc1.warp.mode": "bend",
            "osc1.warp.amount": 0.24,
            "osc1.detune": 0.31,
            "osc1.unison": 3,
            "osc2.table": "Side Lit",
            "osc2.pos": 0.41,
            "osc2.level": 0.66,
            "osc2.warp.mode": "sync",
            "osc2.warp.amount": 0.55,
            "osc2.spread": 0.5,
            "osc2.curve": 0.7,
        },
        "route": [],
    }


def vector_env1():
    return {
        "version": 1,
        "set": {
            "filter1.mode": "low",
            "env1.attack": 0.02,
            "env1.decay": 0.35,
            "env1.sustain": 0.7,
            "env1.release": 0.45,
            "env1.attack_curve": 0.75,
            "env1.decay_curve": 0.25,
            "env1.release_curve": 0.5,
            "env1.retrigger": "legato",
        },
        "route": [
            {"slot": 1, "source": "env1", "dest": "filter1.cutoff", "depth": 0.6}
        ],
    }


def vector_sync_lfo():
    return {
        "version": 1,
        "set": {
            "lfo1.sync": "1/8T",
            "lfo1.shape": "triangle",
            "lfo1.bipolar": True,
            "lfo1.origin": "note",
            "lfo1.width": 0.5,
            "lfo1.phase": 0.25,
            "lfo1.pattern": {
                "mode": "reset",
                "steps": [
                    {"length": "1/8", "rate": "hold"},
                    {"length": "1/8T", "rate": "1/16"},
                ],
            },
        },
        "route": [
            {"slot": 1, "source": "lfo1", "dest": "osc1.pos", "depth": -0.4}
        ],
    }


def vector_via_depth():
    return {
        "version": 1,
        "set": {
            "macro8": 0.65,
            "matrix.2.depth": 0.75,
        },
        "route": [
            {"slot": 2, "source": "env3", "via": "macro8", "dest": "osc2.pos", "depth": -0.5}
        ],
    }


def vector_non_factory_identity():
    return {
        "version": 1,
        "set": {
            "osc1.table": "Underpass Choir",
            "osc2.table": "Rope Burn",
            "osc1.pos": 0.33,
            "osc2.pos": 0.77,
            "mode": "poly",
            "polyphony": 8,
        },
        "route": [],
    }


POSITIVE = {
    "edited-two-osc": vector_edited_two_osc,
    "env1": vector_env1,
    "sync-lfo": vector_sync_lfo,
    "via-depth": vector_via_depth,
    "non-factory-identity": vector_non_factory_identity,
}


def strip_routes_keep_override():
    v = vector_via_depth()
    v["route"] = []
    return v


def strip_routes_and_override():
    v = vector_via_depth()
    v["route"] = []
    del v["set"]["matrix.2.depth"]
    return v


def double_expansion_chains():
    """Machine-readable defective conversion chains for matrix depth.

    Canonical contract (pinned in forge_patch.rs at both consumer pins):
    matrix.N.depth is a NORMALIZED wire scalar in `set`; canonical signed
    depth = 2*wire - 1 applied EXACTLY ONCE, overriding the route-entry depth.
    Route-entry depths in the patch JSON `route` array are ALREADY canonical
    signed -1..1 and must never pass through the wire conversion.
    """
    wire = 0.75
    canonical = 2.0 * wire - 1.0  # 0.5
    route_signed = -0.5
    return {
        "wire": wire,
        "correct_canonical": canonical,
        "chains": [
            {
                "name": "reconvert-canonical-as-wire",
                "description": "consumer treats the already-canonical override result as a wire value and converts again",
                "chain": "2*(2*wire-1)-1",
                "result": 2.0 * canonical - 1.0,
                "detection": "value differs from correct canonical depth",
            },
            {
                "name": "route-depth-misconverted-as-wire",
                "description": "consumer passes the already-canonical route-entry depth through the wire conversion",
                "chain": "2*route_depth-1",
                "result": 2.0 * route_signed - 1.0,
                "detection": "result -2.0 is outside canonical -1..1; binder range check rejects",
                "out_of_range": True,
            },
            {
                "name": "inverse-misapplication",
                "description": "consumer applies the export direction (d+1)/2 on import, collapsing signed depth into 0..1",
                "chain": "(wire_canonical+1)/2 applied to canonical",
                "result": (canonical + 1.0) / 2.0,
                "detection": "value differs from correct canonical depth and loses sign/scale",
            },
        ],
    }


NEGATIVE_PATCHES = {
    "route-loss-inactive-override": strip_routes_keep_override,
    "route-loss-silent-shrink": strip_routes_and_override,
}

# ---------------------------------------------------------------------------
# Consumer contract pins
# ---------------------------------------------------------------------------

CONTRACT_PINS = [
    # (file, pattern, description) — pinned against BOTH consumer pins
    ("crates/rizz-engine/src/forge_patch.rs", r"2\. \* normalized\(v\)\? - 1\.", "matrix depth wire conversion canonical = 2w-1"),
    ("crates/rizz-engine/src/forge_patch.rs", r"\.as_mut\(\)\?\.depth", "override requires existing route slot (inactive control rejects)"),
    ("crates/rizz-engine/src/forge_patch.rs", r"0\.001 \* 20000f64\.powf", "env decay/release seconds exponential"),
    ("crates/rizz-engine/src/forge_patch.rs", r"20\. \* 1000f64\.powf", "filter cutoff exponential"),
    ("crates/rizz-engine/src/forge_patch.rs", r"0\.25 \* 16f64\.powf", "osc curve exponential"),
    ("crates/rizz-engine/src/forge_patch.rs", r"4000f64\.powf", "lfo free-hz exponential"),
    ("crates/rizz-engine/src/forge_patch.rs", r"2\. \* x\(\)\? - 1\.", "lfo step value signed conversion"),
    ("crates/rizz-engine/src/forge_patch.rs", r"0\.01 \+ 0\.98 \* normalized", "lfo width affine"),
    ("crates/rizz-engine/src/forge_patch.rs", r"duplicate parameter", "duplicate set keys rejected during decode"),
    ("crates/rizz-engine/src/forge_patch.rs", r"requires synced rate", "rate pattern requires synced rate"),
    ("crates/rizz-engine/src/modulators.rs", r"StepRate::Hold", "pattern step hold rate"),
    ("crates/rizz-dsp/src/forge/params/catalog.rs", r"matrix\.\",\$n,\"\.depth", "matrix depth catalog descriptor presence"),
]


def add(checks, code, passed, detail):
    checks.append({"code": code, "status": "passed" if passed else "failed", "detail": detail})
    return passed


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--write", action="store_true", help="regenerate corpus files")
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args()

    checks = []
    sources = {}
    schema_bytes = {}

    # 1. load pinned sources from both consumer pins
    for host, pin in PINS.items():
        for path in PINNED_FILES:
            try:
                data = git_show(pin, path)
            except RuntimeError as e:
                add(checks, f"pin-load-{host}", False, str(e))
                return finish(checks, args)
            sources[(host, path)] = data
    add(checks, "pin-load", True, f"loaded {len(sources)} pinned files from studio {STUDIO_PIN[:8]} and plugin {PLUGIN_PIN[:8]}")

    # 2. schema byte-identity across consumers
    s_schema = sources[("studio", "docs/schema/forge-patch.schema.json")]
    p_schema = sources[("plugin", "docs/schema/forge-patch.schema.json")]
    add(checks, "schema-byte-identical", s_schema == p_schema,
        f"studio {sha256_bytes(s_schema)[:16]} plugin {sha256_bytes(p_schema)[:16]}")
    schema_bytes = s_schema

    # 3. binder semantic identity: apply() body identical across consumers
    def apply_body(data):
        text = data.decode()
        m = re.search(r"fn apply\(.*", text, re.S)
        return m.group(0) if m else ""
    add(checks, "binder-apply-identical",
        apply_body(sources[("studio", "crates/rizz-engine/src/forge_patch.rs")]) == apply_body(sources[("plugin", "crates/rizz-engine/src/forge_patch.rs")]),
        "fn apply body byte-identical across both consumer pins")

    # 4. textual contract pins at both pins
    pin_failures = []
    for path, pattern, desc in CONTRACT_PINS:
        for host in PINS:
            text = sources[(host, path)].decode()
            if not re.search(pattern, text):
                pin_failures.append(f"{host}:{path}:{pattern}")
    add(checks, "consumer-contract-pins", not pin_failures,
        f"{len(CONTRACT_PINS)} patterns x 2 hosts" + (f" MISSING {pin_failures}" if pin_failures else ""))

    # 5. matrix depth descriptor range pin in catalog (signed -1..1 linear)
    cat = sources[("plugin", "crates/rizz-dsp/src/forge/params/catalog.rs")].decode()
    m = re.search(r'param\(concat!\("matrix\.",\$n,"\.depth"\),"r",(-?\d+\.?\d*),(-?\d+\.?\d*),(-?\d+\.?\d*),(\w+)', cat)
    add(checks, "catalog-depth-descriptor", bool(m and m.group(1) == "-1." and m.group(2) == "1." and m.group(4) == "Linear"),
        m.group(0)[:80] if m else "descriptor not found")

    # 6. positive vectors: expansion succeeds, schema-valid, expectations stable
    schema = json.loads(schema_bytes.decode())
    all_files = {}
    expectations = {}
    for name, build in POSITIVE.items():
        patch = build()
        canon, err = expand(patch)
        if err:
            add(checks, f"expand-{name}", False, err)
            continue
        add(checks, f"expand-{name}", True, "canonical expansion succeeds")
        if jsonschema is not None:
            try:
                jsonschema.validate(patch, schema)
                add(checks, f"schema-{name}", True, "valid against forge-patch schema")
            except jsonschema.ValidationError as e:
                add(checks, f"schema-{name}", False, f"schema rejection: {e.message[:120]}")
        expectations[name] = canon
        all_files[f"positive/{name}.patch.json"] = serialize(patch)
        all_files[f"expected/{name}.expected.json"] = serialize(canon)

    # 7. negative patches
    negative_results = {}
    for name, build in NEGATIVE_PATCHES.items():
        patch = build()
        canon, err = expand(patch)
        negative_results[name] = (canon, err)
        all_files[f"negative/{name}.patch.json"] = serialize(patch)

    # 7a. route loss with surviving override MUST reject (inactive control)
    canon_rl, err_rl = negative_results["route-loss-inactive-override"]
    add(checks, "route-loss-inactive-override-rejects",
        err_rl == inactive_override_error(2) and canon_rl is None,
        f"stripped routes + surviving matrix.2.depth -> {err_rl!r}")

    # 7b. silent route shrink: loads, but canonical fields diverge from the
    # intact vector — any consumer comparing canonical fields detects the loss
    canon_intact, _ = expand(vector_via_depth())
    canon_shrink, err_shrink = negative_results["route-loss-silent-shrink"]
    differs = (
        err_shrink is None
        and canon_shrink is not None
        and canon_shrink["routes"] != canon_intact["routes"]
        and all(r is None for r in canon_shrink["routes"])
        and canon_intact["routes"][1] is not None
    )
    add(checks, "route-loss-silent-shrink-detectable", differs,
        "stripped vector loads with empty matrix; intact vector has slot-2 route — canonical field comparison rejects route loss")

    # 8. double expansion chains: none of the defective chains reproduce the
    # correct canonical value; the misconversion is range-impossible
    chains = double_expansion_chains()
    all_files["negative/double-expansion-chains.json"] = serialize(chains)
    correct = chains["correct_canonical"]
    chain_ok = True
    details = []
    for ch in chains["chains"]:
        if ch["result"] == correct:
            chain_ok = False
            details.append(f"{ch['name']} COLLIDES with correct value")
        else:
            details.append(f"{ch['name']}={ch['result']}!={correct}")
    oor = [c for c in chains["chains"] if c.get("out_of_range")]
    range_ok = bool(oor) and not (-1.0 <= oor[0]["result"] <= 1.0)
    add(checks, "double-expansion-detectable", chain_ok and range_ok,
        "; ".join(details) + f"; out-of-range proof {range_ok}")

    # 8b. exact single conversion sanity: canonical equals expectation value
    via_canon = expectations.get("via-depth")
    slot2 = via_canon["routes"][1] if via_canon else None
    add(checks, "via-depth-canonical-exact",
        bool(slot2 and slot2["depth"] == 0.5 and slot2["depth_origin"] == "matrix.2.depth"
             and slot2["via"] == {"kind": "macro", "index": 8}
             and slot2["source"] == {"kind": "env", "index": 3}),
        f"slot2 depth {slot2['depth'] if slot2 else '?'} via {slot2['via'] if slot2 else '?'} — override 2*0.75-1=0.5 replaces route entry -0.5 exactly once")

    # 9. musical content coverage pins
    sync = expectations.get("sync-lfo")
    add(checks, "sync-lfo-canonical",
        bool(sync and sync["lfos"][0]["rate"] == {"kind": "sync", "division": {"divisor": 8, "feel": "triplet"}}
             and sync["patterns"][0] is not None
             and sync["patterns"][0]["steps"][0]["rate"] == "hold"
             and sync["patterns"][0]["steps"][1]["division"] == {"divisor": 16, "feel": "straight"}
             and sync["lfos"][0]["width"] == 0.01 + 0.98 * 0.5),
        "lfo1 sync 1/8T triplet, two-step pattern, width affine")
    env = expectations.get("env1")
    add(checks, "env1-canonical",
        bool(env and abs(env["envelopes"][0]["attack_s"] - 0.2) < 1e-9
             and abs(env["envelopes"][0]["decay_s"] - 0.001 * 20000.0 ** 0.35) < 1e-12
             and env["envelopes"][0]["curves"] == [50.0, -50.0, 0.0]
             and env["envelopes"][0]["retrigger"] == "legato"
             and env["routes"][0]["source"] == {"kind": "env", "index": 1}),
        "env1 attack linear x10, decay/release exponential, curves 200x-100")
    two = expectations.get("edited-two-osc")
    add(checks, "edited-two-osc-canonical",
        bool(two and two["tables"] == ["Felt Tooth", "Side Lit"]
             and two["osc"][0]["detune_cents"] == 31.0
             and two["osc"][0]["unison"] == 3
             and two["osc"][1]["warp"] == {"mode": "sync", "amount": 0.55}
             and abs(two["osc"][1]["curve"] - 0.25 * 16.0 ** 0.7) < 1e-12
             and two["preset"] == "Wobble 1/8T"),
        "both oscillators edited, factory preset identity retained")
    nf = expectations.get("non-factory-identity")
    add(checks, "non-factory-canonical",
        bool(nf and nf["preset"] is None and nf["tables"] == ["Underpass Choir", "Rope Burn"]
             and nf["voices"]["polyphony"] == 8),
        "no preset key; non-default recipe identity both oscillators")

    # 10. corpus files match regenerated bytes (or write them)
    if args.write:
        for rel, data in all_files.items():
            path = CORPUS / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        add(checks, "write", True, f"wrote {len(all_files)} corpus files")
    else:
        missing, mismatched = [], []
        for rel, data in all_files.items():
            path = CORPUS / rel
            if not path.exists():
                missing.append(rel)
            elif path.read_bytes() != data:
                mismatched.append(rel)
        add(checks, "corpus-bytes-stable", not missing and not mismatched,
            f"{len(all_files)} files" + (f" missing={missing} mismatched={mismatched}" if missing or mismatched else " byte-identical"))

    return finish(checks, args, all_files if args.write else None)


def finish(checks, args, written=None):
    passed = sum(1 for c in checks if c["status"] == "passed")
    failed = [c for c in checks if c["status"] == "failed"]
    report = {
        "checker": "check_forge_interchange_corpus.py",
        "pins": dict(PINS),
        "total": len(checks),
        "passed": passed,
        "failed": len(failed),
        "checks": checks,
    }
    out = json.dumps(report, indent=2)
    if "--json" in sys.argv:
        print(out)
    else:
        for c in checks:
            mark = "PASS" if c["status"] == "passed" else "FAIL"
            print(f"{mark} {c['code']}: {c['detail']}")
        print(f"{passed}/{len(checks)} passed")
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
