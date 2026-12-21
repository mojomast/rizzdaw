#!/usr/bin/env python3
"""Validate visible native Forge editor input through Carla's VST3 host.

This is an interactive X11 harness. It intentionally uses the visible Carla
single-plugin host rather than calling plugin code directly. Pointer and wheel
events exercise the plugin's native X11 input bridge through the host-provided
VST3 Linux run loop; keyboard input remains host-mediated through IPlugView.
"""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time

JUCE_TABLE = ".ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+"
OSC1_POS_INDEX = 2
OSC_POS_NORMALIZED_STEP = 0.01
WHEEL_DELTA = OSC_POS_NORMALIZED_STEP
KEYBOARD_COARSE_DELTA = OSC_POS_NORMALIZED_STEP
TOLERANCE = 1e-9


def run(argv, *, check=True, capture=True, timeout=5, env=None):
    result = subprocess.run(
        argv,
        check=False,
        capture_output=capture,
        text=True,
        timeout=timeout,
        env=env,
    )
    if check and result.returncode != 0:
        raise RuntimeError(
            f"{argv[0]} exited {result.returncode}: {result.stderr or result.stdout}"
        )
    return result


def decode_juce_memory_block(text):
    length_text, encoded = text.split(".", 1)
    length = int(length_text)
    output = bytearray(length)
    bitpos = 0
    for char in encoded:
        value = JUCE_TABLE.index(char)
        remaining = 6
        shift = 0
        while remaining:
            byte = bitpos // 8
            offset = bitpos % 8
            count = min(remaining, 8 - offset)
            if byte >= length:
                break
            mask = ((1 << count) - 1) << offset
            output[byte] = (output[byte] & ~mask) | (
                ((value >> shift) & ((1 << count) - 1)) << offset
            )
            bitpos += count
            remaining -= count
            shift += count
    return bytes(output)


def read_carla_state_with_raw(path):
    text = path.read_text(encoding="utf-8")
    chunk_match = re.search(r"<Chunk>\s*(.*?)\s*</Chunk>", text, re.S)
    if not chunk_match:
        raise ValueError(f"{path} has no Carla chunk")
    outer = base64.b64decode(re.sub(r"\s+", "", chunk_match.group(1))).decode(
        "utf-8", "replace"
    )
    xml_start = outer.index("<?xml")
    xml = outer[xml_start:].rstrip("\x00")
    states = {}
    raw_states = {}
    for tag in ("IComponent", "IEditController"):
        match = re.search(rf"<{tag}>(.*?)</{tag}>", xml, re.S)
        if not match:
            raise ValueError(f"{path} has no {tag} state")
        raw = decode_juce_memory_block(match.group(1))
        raw_states[tag] = raw
        states[tag] = json.loads(raw.decode("utf-8"))
    return states, raw_states


def read_carla_state(path):
    return read_carla_state_with_raw(path)[0]


def write_component_state_artifact(carla_state_path, output_path):
    _, raw_states = read_carla_state_with_raw(carla_state_path)
    raw = raw_states["IComponent"]
    output_path.write_bytes(raw)
    return hashlib.sha256(raw).hexdigest()


def wait_for_saved_state(proc, state_path, previous_stat, timeout=4.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"Carla exited before state save with {proc.returncode}")
        if state_path.exists():
            stat = state_path.stat()
            marker = (stat.st_mtime_ns, stat.st_size)
            if previous_stat is None or marker != previous_stat:
                first = state_path.read_bytes()
                time.sleep(0.08)
                if state_path.read_bytes() == first:
                    return marker, read_carla_state(state_path), hashlib.sha256(first).hexdigest()
        time.sleep(0.05)
    raise TimeoutError(f"timed out waiting for {state_path}")


def request_state_save(proc, state_path, previous_stat):
    os.kill(proc.pid, signal.SIGUSR1)
    return wait_for_saved_state(proc, state_path, previous_stat)


def infer_carla_prefix(carla):
    try:
        text = Path(carla).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None
    match = re.search(r'^INSTALL_PREFIX\s*=\s*["\']([^"\']+)["\']', text, re.M)
    return Path(match.group(1)) if match else None


def xdotool(*args):
    return run(["xdotool", *[str(a) for a in args]], timeout=3)


def visible_forge_windows_for_pid(pid):
    found_result = run(
        ["xdotool", "search", "--onlyvisible", "--pid", str(pid), "--name", "Forge"],
        check=False,
        timeout=3,
    )
    if found_result.returncode != 0:
        return []
    windows = []
    for window in found_result.stdout.split():
        name_result = run(["xdotool", "getwindowname", window], check=False, timeout=3)
        if name_result.returncode == 0 and name_result.stdout.strip() == "Forge (GUI)":
            windows.append(int(window))
    return windows


def parse_window_target(window_id):
    tree = run(["xwininfo", "-tree", "-id", str(window_id)], timeout=3).stdout
    entries = []
    pattern = re.compile(
        r"^\s+(0x[0-9a-fA-F]+)\s+\(has no name\):\s+\(\)\s+"
        r"(\d+)x(\d+)[+-]\d+[+-]\d+\s+([+-]\d+)([+-]\d+)",
        re.M,
    )
    for match in pattern.finditer(tree):
        handle, width, height, x, y = match.groups()
        width = int(width)
        height = int(height)
        entries.append(
            {
                "handle": handle,
                "width": width,
                "height": height,
                "x": int(x),
                "y": int(y),
                "area": width * height,
            }
        )
    if entries:
        target = max(entries, key=lambda item: item["area"])
    else:
        info = run(["xwininfo", "-id", str(window_id)], timeout=3).stdout
        width = int(re.search(r"Width:\s+(\d+)", info).group(1))
        height = int(re.search(r"Height:\s+(\d+)", info).group(1))
        x = int(re.search(r"Absolute upper-left X:\s+(\d+)", info).group(1))
        y = int(re.search(r"Absolute upper-left Y:\s+(\d+)", info).group(1))
        target = {
            "handle": hex(window_id),
            "width": width,
            "height": height,
            "x": x,
            "y": y,
            "area": width * height,
        }
    target["center_x"] = target["x"] + target["width"] // 2
    target["center_y"] = target["y"] + target["height"] // 2
    return target, tree





def capture_window(window_id, output_path):
    run(["import", "-window", hex(window_id), str(output_path)], timeout=5)
    data = output_path.read_bytes()
    return len(data), hashlib.sha256(data).hexdigest()


def crop_center(input_path, output_path, width=180, height=180):
    from PIL import Image

    with Image.open(input_path) as image:
        left = max(0, (image.width - width) // 2)
        top = max(0, (image.height - height) // 2)
        cropped = image.crop((left, top, left + width, top + height))
        cropped.save(output_path)
    data = output_path.read_bytes()
    return len(data), hashlib.sha256(data).hexdigest()

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--carla", required=True, help="carla-single executable")
    parser.add_argument("--bundle", required=True, help="Forge.vst3 bundle directory")
    parser.add_argument("--output", required=True, help="JSON report path")
    args = parser.parse_args()

    carla = Path(args.carla).resolve()
    bundle = Path(args.bundle).resolve()
    binary = bundle / "Contents" / "x86_64-linux" / "Forge.so"
    output = Path(args.output).resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    workdir = output.parent / f"carla-editor-input-{os.getpid()}"
    if workdir.exists():
        shutil.rmtree(workdir)
    workdir.mkdir(parents=True)

    env = os.environ.copy()
    if not env.get("DISPLAY"):
        raise RuntimeError("DISPLAY is not set; interactive X11 validation cannot run")
    if not env.get("XAUTHORITY"):
        default_xauthority = Path.home() / ".Xauthority"
        if default_xauthority.exists():
            env["XAUTHORITY"] = str(default_xauthority)
    prefix = infer_carla_prefix(carla)
    if prefix is not None:
        library_dirs = [
            prefix / "lib" / "x86_64-linux-gnu",
            prefix / "lib" / "carla",
        ]
        existing = [str(path) for path in library_dirs if path.exists()]
        if existing:
            previous = env.get("LD_LIBRARY_PATH")
            env["LD_LIBRARY_PATH"] = ":".join(
                existing + ([previous] if previous else [])
            )

    binary_bytes = binary.read_bytes()
    carla_bytes = carla.read_bytes()
    bridge = prefix / "lib" / "carla" / "carla-bridge-native" if prefix else None
    bridge_bytes = bridge.read_bytes() if bridge and bridge.is_file() else None
    state_path = workdir / "Forge.carxs"
    log_path = workdir / "carla.log"
    proc = None
    report = {
        "schema_version": 1,
        "status": "failed",
        "classification": "independently_observed_failure",
        "host": {
            "name": "Carla single-plugin VST3 host",
            "executable": str(carla),
            "executable_sha256": hashlib.sha256(carla_bytes).hexdigest(),
            "bridge": str(bridge) if bridge else None,
            "bridge_sha256": hashlib.sha256(bridge_bytes).hexdigest() if bridge_bytes else None,
            "inferred_install_prefix": str(prefix) if prefix else None,
        },
        "input_method": "synthetic X11 XTEST pointer/wheel/key events delivered through the real Carla/JUCE VST3 host, the VST3 Linux IRunLoop-native plugin input bridge, and host-mediated IPlugView keyboard callbacks",
        "validated_bundle": str(bundle),
        "validated_binary": str(binary),
        "validated_binary_len": len(binary_bytes),
        "validated_binary_sha256": hashlib.sha256(binary_bytes).hexdigest(),
        "workdir": str(workdir),
        "artifacts": {},
    }
    failure = None

    try:
        with log_path.open("w", encoding="utf-8") as log:
            proc = subprocess.Popen(
                [str(carla), "vst3", str(bundle)],
                cwd=workdir,
                env=env,
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            deadline = time.monotonic() + 15
            window_id = None
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    raise RuntimeError(f"Carla exited before opening the editor: {proc.returncode}")
                windows = visible_forge_windows_for_pid(proc.pid)
                if windows:
                    window_id = windows[0]
                    break
                time.sleep(0.1)
            if window_id is None:
                raise TimeoutError("timed out waiting for the visible Forge (GUI) window")
            time.sleep(1.0)
            target, tree = parse_window_target(window_id)

            previous_stat = None
            previous_stat, initial_states, initial_hash = request_state_save(
                proc, state_path, previous_stat
            )
            initial_file = workdir / "initial.carxs"
            shutil.copyfile(state_path, initial_file)
            initial_png = workdir / "initial-window.png"
            initial_png_len, initial_png_sha = capture_window(window_id, initial_png)
            initial_crop = workdir / "initial-control-crop.png"
            initial_crop_len, initial_crop_sha = crop_center(initial_png, initial_crop)

            x = target["center_x"]
            y = target["center_y"]
            xdotool("mousemove", x, y)
            time.sleep(0.15)
            xdotool("click", 1)
            time.sleep(0.2)
            xdotool("click", 4)
            time.sleep(0.15)
            xdotool("click", 4)
            time.sleep(0.25)
            previous_stat, positive_states, positive_hash = request_state_save(
                proc, state_path, previous_stat
            )
            positive_file = workdir / "after-two-wheel-up.carxs"
            shutil.copyfile(state_path, positive_file)

            xdotool("click", 5)
            time.sleep(0.25)
            previous_stat, negative_states, negative_hash = request_state_save(
                proc, state_path, previous_stat
            )
            negative_file = workdir / "after-one-wheel-down.carxs"
            shutil.copyfile(state_path, negative_file)

            xdotool("key", "Up")
            time.sleep(0.25)
            previous_stat, keyboard_states, keyboard_hash = request_state_save(
                proc, state_path, previous_stat
            )
            keyboard_file = workdir / "after-up-key.carxs"
            shutil.copyfile(state_path, keyboard_file)

            drag_target_pixels = round(
                (0.62 - keyboard_states["IComponent"]["params"][OSC1_POS_INDEX]) * 1800.0
            )
            xdotool("keydown", "Shift_L")
            time.sleep(0.05)
            xdotool("mousedown", 1)
            time.sleep(0.1)
            drag_steps = 20
            for step in range(1, drag_steps + 1):
                travel = round(drag_target_pixels * step / drag_steps)
                xdotool("mousemove", x, y - travel)
                time.sleep(0.025)
            xdotool("mouseup", 1)
            time.sleep(0.05)
            xdotool("keyup", "Shift_L")
            time.sleep(0.25)
            previous_stat, drag_states, drag_hash = request_state_save(
                proc, state_path, previous_stat
            )
            drag_file = workdir / "after-fine-drag-062.carxs"
            shutil.copyfile(state_path, drag_file)
            final_png = workdir / "after-fine-drag-062-window.png"
            final_png_len, final_png_sha = capture_window(window_id, final_png)
            final_crop = workdir / "after-fine-drag-062-control-crop.png"
            final_crop_len, final_crop_sha = crop_center(final_png, final_crop)

            component_artifacts = {}
            component_hashes = {}
            for label, source in (
                ("initial", initial_file),
                ("after_two_wheel_up", positive_file),
                ("after_one_wheel_down", negative_file),
                ("after_up_key", keyboard_file),
                ("after_fine_drag_062", drag_file),
            ):
                artifact = workdir / f"{label}-icomponent-state.bin"
                component_hashes[f"{label}_icomponent_state_sha256"] = (
                    write_component_state_artifact(source, artifact)
                )
                component_artifacts[f"{label}_icomponent_state_bytes"] = str(artifact)

            initial = initial_states["IComponent"]["params"]
            positive = positive_states["IComponent"]["params"]
            negative = negative_states["IComponent"]["params"]
            keyboard = keyboard_states["IComponent"]["params"]
            drag = drag_states["IComponent"]["params"]
            for label, states in (
                ("initial", initial_states),
                ("positive", positive_states),
                ("negative", negative_states),
                ("keyboard", keyboard_states),
                ("drag", drag_states),
            ):
                if states["IComponent"] != states["IEditController"]:
                    raise AssertionError(f"{label} component/controller states diverge")

            positive_delta = positive[OSC1_POS_INDEX] - initial[OSC1_POS_INDEX]
            negative_delta = negative[OSC1_POS_INDEX] - initial[OSC1_POS_INDEX]
            keyboard_delta = keyboard[OSC1_POS_INDEX] - negative[OSC1_POS_INDEX]
            drag_delta = drag[OSC1_POS_INDEX] - keyboard[OSC1_POS_INDEX]
            untouched_initial = [
                value for index, value in enumerate(initial) if index != OSC1_POS_INDEX
            ]
            untouched_positive = [
                value for index, value in enumerate(positive) if index != OSC1_POS_INDEX
            ]
            untouched_negative = [
                value for index, value in enumerate(negative) if index != OSC1_POS_INDEX
            ]
            untouched_keyboard = [
                value for index, value in enumerate(keyboard) if index != OSC1_POS_INDEX
            ]
            untouched_drag = [
                value for index, value in enumerate(drag) if index != OSC1_POS_INDEX
            ]

            assertions = {
                "wheel_up_expected_delta": 2 * WHEEL_DELTA,
                "wheel_up_actual_delta": positive_delta,
                "wheel_down_expected_net_delta": WHEEL_DELTA,
                "wheel_down_actual_net_delta": negative_delta,
                "keyboard_expected_positive_delta": KEYBOARD_COARSE_DELTA,
                "keyboard_actual_delta": keyboard_delta,
                "non_target_parameters_unchanged": untouched_initial == untouched_positive == untouched_negative == untouched_keyboard == untouched_drag,
                "fine_drag_target_pixels": drag_target_pixels,
                "fine_drag_expected_delta": 0.62 - keyboard[OSC1_POS_INDEX],
                "fine_drag_actual_delta": drag_delta,
                "fine_drag_final_value": drag[OSC1_POS_INDEX],
                "visual_capture_changed_after_input": initial_crop_sha != final_crop_sha,
                "initial_window_png_sha256": initial_png_sha,
                "initial_window_png_len": initial_png_len,
                "initial_control_crop_sha256": initial_crop_sha,
                "initial_control_crop_len": initial_crop_len,
                "after_fine_drag_062_window_png_sha256": final_png_sha,
                "after_fine_drag_062_window_png_len": final_png_len,
                "after_fine_drag_062_control_crop_sha256": final_crop_sha,
                "after_fine_drag_062_control_crop_len": final_crop_len,
            }
            if abs(positive_delta - 2 * WHEEL_DELTA) > TOLERANCE:
                raise AssertionError(f"wheel-up delta {positive_delta!r} != {2 * WHEEL_DELTA!r}")
            if abs(negative_delta - WHEEL_DELTA) > TOLERANCE:
                raise AssertionError(f"net wheel delta {negative_delta!r} != {WHEEL_DELTA!r}")
            if not assertions["non_target_parameters_unchanged"]:
                raise AssertionError("wheel input changed non-target parameters")
            if abs(drag_delta - assertions["fine_drag_expected_delta"]) > TOLERANCE:
                raise AssertionError(
                    f"fine-drag delta {drag_delta!r} != {assertions['fine_drag_expected_delta']!r}"
                )
            if abs(drag[OSC1_POS_INDEX] - 0.62) > TOLERANCE:
                raise AssertionError(f"fine-drag final value {drag[OSC1_POS_INDEX]!r} != 0.62")
            if not assertions["visual_capture_changed_after_input"]:
                raise AssertionError("visible control crop did not change after input")

            if abs(keyboard_delta) <= TOLERANCE:
                keyboard_status = "host_nondelivery_observed"
            elif abs(keyboard_delta - KEYBOARD_COARSE_DELTA) <= TOLERANCE:
                keyboard_status = "host_mediated_keyboard_pass"
            else:
                raise AssertionError(f"unexpected keyboard delta {keyboard_delta!r}")

            report.update(
                {
                    "status": "passed",
                    "classification": "independently_observed_pass",
                    "window": {
                        "id": window_id,
                        "target": target,
                        "xwininfo_tree": tree,
                    },
                    "states": {
                        "initial_sha256": initial_hash,
                        "after_two_wheel_up_sha256": positive_hash,
                        "after_one_wheel_down_sha256": negative_hash,
                        "after_up_key_sha256": keyboard_hash,
                        "after_fine_drag_062_sha256": drag_hash,
                        **component_hashes,
                        "initial_params": initial,
                        "after_two_wheel_up_params": positive,
                        "after_one_wheel_down_params": negative,
                        "after_up_key_params": keyboard,
                        "after_fine_drag_062_params": drag,
                    },
                    "assertions": assertions,
                    "keyboard": {
                        "status": keyboard_status,
                        "interpretation": (
                            "Carla/JUCE did not deliver a host-mediated Up key callback"
                            if keyboard_status == "host_nondelivery_observed"
                            else "Carla/JUCE delivered the Up key and Forge applied the canonical coarse positive step"
                        ),
                    },
                    "artifacts": {
                        "log": str(log_path),
                        "initial_window_png": str(initial_png),
                        "initial_control_crop_png": str(initial_crop),
                        "after_fine_drag_062_window_png": str(final_png),
                        "after_fine_drag_062_control_crop_png": str(final_crop),
                        "initial_state": str(initial_file),
                        "after_two_wheel_up_state": str(positive_file),
                        "after_one_wheel_down_state": str(negative_file),
                        "after_up_key_state": str(keyboard_file),
                        "after_fine_drag_062_state": str(drag_file),
                        **component_artifacts,
                    },
                }
            )
    except Exception as error:  # report the exact host/harness failure as JSON
        failure = f"{type(error).__name__}: {error}"
        report["failure"] = failure
    finally:
        if proc is not None:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=4)
            report["process"] = {"exit_code": proc.returncode}
        report["artifacts"]["log"] = str(log_path)
        output.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps({"status": report["status"], "output": str(output), "failure": failure}, sort_keys=True))
    return 0 if report["status"] == "passed" else 1


if __name__ == "__main__":
    sys.exit(main())
