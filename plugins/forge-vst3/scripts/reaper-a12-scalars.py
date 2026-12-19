#!/usr/bin/env python3
"""Validate the A1.2 seven-scalar editor in the real REAPER Linux host.

This harness uses scripted XTEST pointer input against the packaged VST3 editor
while REAPER is playing two independent Forge instances. XTEST is synthetic at
the X server boundary, but events pass through the real REAPER/VST3 host and
the plugin's native X11/run-loop input path.
"""

import argparse
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import threading
import time

A11_PATH = Path(__file__).with_name("reaper-a11-osc1.py")
spec = importlib.util.spec_from_file_location("forge_reaper_a11", A11_PATH)
a11 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(a11)

TOLERANCE = 1e-6
SURFACE_LOGICAL_WIDTH = 288.0
SURFACE_LOGICAL_HEIGHT = 224.0
CONTROL_WIDTH = 60.0
CONTROL_HEIGHT = 94.0
CONTROL_GAP_X = 8.0
CONTROL_GAP_Y = 12.0
CONTROL_COLUMNS = 4
ALL_CONTROLS = [
    ("filter1.cutoff", 0, 0.66),
    ("filter2.cutoff", 1, 0.58),
    ("osc1.pos", 2, 0.62),
    ("osc2.pos", 3, 0.24),
    ("osc1.level", 4, 0.62),
    ("osc2.level", 5, 0.22),
    ("glide.time", 6, 0.18),
]
_selected = os.environ.get("FORGE_A12_CONTROLS")
CONTROL_ORDER = [
    control
    for control in ALL_CONTROLS
    if not _selected or control[0] in _selected.split(",")
]


def rotary_flow(logical_width, control_count, compact):
    width, height = (60.0, 94.0) if compact else (76.0, 110.0)
    spacing = 8.0
    columns = max(1, int((logical_width + spacing) // (width + spacing)))
    columns = min(columns, control_count)
    rows = (control_count + columns - 1) // columns
    required_width = columns * width + max(0, columns - 1) * spacing
    required_height = rows * height + max(0, rows - 1) * spacing
    return {
        "columns": columns,
        "rows": rows,
        "width": width,
        "height": height,
        "spacing": spacing,
        "required_width": required_width,
        "required_height": required_height,
    }


def control_center(target, index):
    label_height = 12.0
    chrome_height = 30.0
    logical_width = float(target["width"])
    logical_height = float(target["height"])
    surface_height = max(1.0, logical_height - chrome_height)
    expanded = rotary_flow(logical_width, 7, False)
    expanded_height = expanded["required_height"] + expanded["rows"] * label_height
    use_expanded = (
        expanded["rows"] == 1
        and expanded["required_width"] <= logical_width
        and expanded_height <= surface_height
    )
    flow = rotary_flow(logical_width, 7, not use_expanded)
    flow_height = flow["required_height"] + flow["rows"] * label_height
    x_offset = max(0.0, (logical_width - flow["required_width"]) * 0.5)
    y_offset = chrome_height + max(0.0, (surface_height - flow_height) * 0.5)
    column = index % flow["columns"]
    row = index // flow["columns"]
    local_x = column * (flow["width"] + flow["spacing"])
    local_y = row * (flow["height"] + flow["spacing"])
    control_x = x_offset + local_x
    control_y = y_offset + local_y + row * label_height
    diameter = min(flow["width"], flow["height"] - 34.0)
    logical_x = control_x + flow["width"] * 0.5
    logical_y = control_y + 14.0 + diameter * 0.5
    return (
        round(target["x"] + logical_x),
        round(target["y"] + logical_y),
    )


def embedded_plugin_target(window, timeout=5.0):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        target, tree = a11.parse_window_target(window)
        last = (target, tree)
        children = [child for child in target["x11_children"] if child["area"] > 4]
        if children:
            child = max(children, key=lambda entry: entry["area"])
            embedded = dict(target)
            embedded.update(child)
            embedded["center_x"] = embedded["x"] + embedded["width"] // 2
            embedded["center_y"] = embedded["y"] + embedded["height"] // 2
            return embedded, tree
        time.sleep(0.05)
    if last is None:
        raise TimeoutError("timed out querying the embedded Forge editor window")
    raise TimeoutError("timed out waiting for the embedded Forge plugin X11 child window")


def parse_param_samples(text):
    samples = {}
    for line in text.splitlines():
        match = re.match(
            r"param frame=(\d+) lane=(\d+) index=(\d+) value=([0-9.eE+-]+)", line
        )
        if match:
            frame, lane, index, value = match.groups()
            samples.setdefault((int(lane), int(index)), []).append(
                {"frame": int(frame), "value": float(value)}
            )
    return samples


def latest_param(text, lane, index):
    values = parse_param_samples(text).get((lane, index), [])
    return values[-1]["value"] if values else None


def parse_state(text, prefix):
    state = {}
    pattern = re.compile(
        rf"{re.escape(prefix)} frame=\d+ lane=(\d+) param(\d+)=([0-9.eE+-]+)"
    )
    for lane, index, value in pattern.findall(text):
        state[(int(lane), int(index))] = float(value)
    return state


def parse_readback(path):
    text = Path(path).read_text(errors="replace")
    values = {}
    for line in text.splitlines():
        match = re.match(
            r"readback track=(\d+) fx=(\d+) param(\d+)=([0-9.eE+-]+)", line
        )
        if match:
            track, _fx, index, value = match.groups()
            values[(int(track), int(index))] = float(value)
    return values


def wait_param(proc, log_path, lane, index, expected, timeout=6.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if log_path.exists():
            value = latest_param(log_path.read_text(errors="replace"), lane, index)
            if value is not None and abs(value - expected) <= TOLERANCE:
                return value
        if proc.poll() is not None:
            raise RuntimeError(f"REAPER exited {proc.returncode} while waiting for lane{lane} param{index}")
        time.sleep(0.04)
    text = log_path.read_text(errors="replace") if log_path.exists() else ""
    raise TimeoutError(
        f"lane{lane} param{index} did not reach {expected}; latest={latest_param(text, lane, index)}"
    )


def wait_param_movement(proc, log_path, lane, index, initial, minimum_delta=0.01, timeout=3.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if log_path.exists():
            value = latest_param(log_path.read_text(errors="replace"), lane, index)
            if value is not None and abs(value - initial) >= minimum_delta:
                return value
        if proc.poll() is not None:
            raise RuntimeError(f"REAPER exited {proc.returncode} while waiting for observed drag movement")
        time.sleep(0.03)
    raise TimeoutError(
        f"lane{lane} param{index} did not move observably from {initial}; "
        f"latest={latest_param(log_path.read_text(errors='replace'), lane, index)}"
    )


def drag_control_to(target, control_index, initial, expected, trace, key):
    # Fine rotary travel is exactly 1800 logical points per normalized unit.
    # Convert through the integer pixel travel first, then validate the value
    # actually commanded instead of pretending sub-pixel input exists.
    x, y = control_center(target, control_index)
    drag_pixels = round((expected - initial) * 1800.0)
    effective_target = initial + drag_pixels / 1800.0
    trace.append(
        {
            "event": f"{key}_drag_begin",
            "time": time.time(),
            "x": x,
            "y": y,
            "initial_value": initial,
            "target_value": effective_target,
            "requested_target_value": expected,
            "target_pixels_up": drag_pixels,
        }
    )
    a11.xdotool("mousemove", x, y)
    time.sleep(0.03)
    a11.xdotool("keydown", "Shift_L")
    time.sleep(0.02)
    a11.xdotool("mousedown", 1)
    steps = 24
    for step in range(1, steps + 1):
        travel = round(drag_pixels * step / steps)
        a11.xdotool("mousemove", x, y - travel)
        time.sleep(0.018)
    a11.xdotool("mouseup", 1)
    a11.xdotool("keyup", "Shift_L")
    trace.append({"event": f"{key}_drag_release", "time": time.time(), "steps": steps})
    return effective_target


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--reaper", required=True, help="REAPER executable")
    parser.add_argument("--bundle", required=True, help="packaged Forge.vst3 bundle")
    parser.add_argument("--output", required=True, help="JSON report path")
    args = parser.parse_args()

    output = Path(args.output).resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    work = output.parent / f"reaper-a12-{os.getpid()}"
    if work.exists():
        shutil.rmtree(work)
    (home := work / "home").mkdir(parents=True)
    (home / ".vst3").mkdir()
    (render_dir := work / "render").mkdir()
    (project_dir := work / "projects").mkdir()
    (log_dir := work / "logs").mkdir()
    shutil.copytree(Path(args.bundle).resolve(), home / ".vst3" / "Forge.vst3")
    reaper_bin = a11.prepare_isolated_reaper(args.reaper, work)

    input_token = work / "input-ready"
    final_token = work / "final-ready"
    contention_token = work / "contention-ready"
    postrelease_token = work / "post-release"
    env = os.environ.copy()
    env.update(
        {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "FORGE_A12_LOG": str(log_dir / "a12.lua.log"),
            "FORGE_A12_INPUT_PROJECT": str(project_dir / "a12-input-only.RPP"),
            "FORGE_A12_FINAL_PROJECT": str(project_dir / "a12-final.RPP"),
            "FORGE_A12_RENDER_DIR": str(render_dir),
            "FORGE_A12_RENDER_PATTERN": "a12-input",
            "FORGE_A12_INPUT_READY": str(input_token),
            "FORGE_A12_FINAL_READY": str(final_token),
            "FORGE_A12_CONTENTION_READY": str(contention_token),
            "FORGE_A12_POST_RELEASE": str(postrelease_token),
        }
    )
    if not env.get("DISPLAY"):
        raise RuntimeError("DISPLAY is not set; interactive X11 validation cannot run")

    lua = Path(__file__).with_name("reaper-a12-scalars.lua")
    stdout_path = log_dir / "a12.stdout.log"
    with stdout_path.open("wb") as stdout:
        proc = subprocess.Popen(
            [str(reaper_bin), "-nosplash", "-ignoreerrors", "-new", str(lua)],
            stdout=stdout,
            stderr=subprocess.STDOUT,
            env=env,
        )

    samples = {"peak_rss_kib": 0, "wall_seconds": 0.0}
    monitor = threading.Thread(target=a11.monitor_process, args=(proc, samples), daemon=True)
    monitor.start()
    trace = []
    visual = {}

    try:
        log_path = log_dir / "a12.lua.log"
        a11.wait_for_log(proc, log_path, r"^playback_started state=1", 15)
        trace.append({"event": "playback_started", "time": time.time()})
        a11.wait_for_log(proc, log_path, r"^editor_reopened_during_playback open=true playstate=1", 15)
        trace.append({"event": "editor_reopened_during_playback", "time": time.time()})
        window = a11.wait_for_editor_window(proc.pid)
        target, tree = embedded_plugin_target(window)
        (log_dir / "editor-tree.txt").write_text(tree)
        time.sleep(0.4)
        initial_png = work / "initial-compact.png"
        visual["initial_compact"] = a11.capture_window(target["handle"], initial_png)
        visual["initial_compact_crop"] = a11.crop_center(initial_png, work / "initial-compact-crop.png", 320, 240)

        input_targets = {}
        for key, index, expected in CONTROL_ORDER:
            text = log_path.read_text(errors="replace")
            initial = latest_param(text, 1, index)
            if initial is None:
                raise RuntimeError(f"missing initial host value for lane1 param{index}")
            expected = drag_control_to(target, index, initial, expected, trace, key)
            input_targets[index] = expected
            observed = wait_param(proc, log_path, 1, index, expected)
            trace.append(
                {
                    "event": f"{key}_host_observed",
                    "time": time.time(),
                    "value": observed,
                }
            )

        after_input_png = work / "after-seven-inputs.png"
        visual["after_input"] = a11.capture_window(target["handle"], after_input_png)
        visual["after_input_crop"] = a11.crop_center(after_input_png, work / "after-seven-inputs-crop.png", 320, 240)

        a11.xdotool("windowsize", window, 720, 560)
        time.sleep(0.5)
        expanded_png = work / "expanded.png"
        visual["expanded"] = a11.capture_window(target["handle"], expanded_png)
        visual["expanded_same_size_crop"] = a11.crop_center(expanded_png, work / "expanded-same-size-crop.png", 320, 240)
        expanded_target, expanded_tree = embedded_plugin_target(window)
        (log_dir / "editor-tree-expanded.txt").write_text(expanded_tree)
        a11.xdotool("windowsize", window, 420, 320)
        time.sleep(0.5)
        compact_png = work / "compact-resized.png"
        visual["compact_resized"] = a11.capture_window(target["handle"], compact_png)
        visual["compact_resized_same_size_crop"] = a11.crop_center(compact_png, work / "compact-resized-same-size-crop.png", 320, 240)
        target, tree = embedded_plugin_target(window)
        (log_dir / "editor-tree-compact-resized.txt").write_text(tree)
        visual["compact_expanded_changed"] = (
            visual["expanded_same_size_crop"]["sha256"]
            != visual["compact_resized_same_size_crop"]["sha256"]
        )
        visual["input_changed_from_initial"] = visual["after_input_crop"]["sha256"] != visual["initial_compact_crop"]["sha256"]

        input_token.write_text("ready\n")
        a11.wait_for_log(proc, log_path, r"^inputonlysaved frame=", 10)
        trace.append({"event": "input_only_project_saved", "time": time.time()})

        text = log_path.read_text(errors="replace")
        osc_initial = latest_param(text, 1, 2)
        if osc_initial is None or abs(osc_initial - 0.62) > TOLERANCE:
            raise RuntimeError(f"osc1.pos was not at the input-only value before contention: {osc_initial}")
        x, y = control_center(target, 2)
        drag_pixels = round((0.80 - osc_initial) * 1800.0)
        trace.append(
            {
                "event": "contention_drag_begin",
                "time": time.time(),
                "x": x,
                "y": y,
                "initial_value": osc_initial,
                "target_value": 0.80,
                "target_pixels_up": drag_pixels,
            }
        )
        a11.xdotool("mousemove", x, y)
        time.sleep(0.03)
        a11.xdotool("keydown", "Shift_L")
        a11.xdotool("mousedown", 1)
        steps = 42
        contention_triggered = False
        contention_motion_steps = 0
        for step in range(1, steps + 1):
            travel = round(drag_pixels * step / steps)
            a11.xdotool("mousemove", x, y - travel)
            contention_motion_steps += 1
            time.sleep(0.018)
            if step == 6 and not contention_triggered:
                moved = wait_param_movement(proc, log_path, 1, 2, osc_initial)
                contention_token.write_text("ready\n")
                contention_triggered = True
                trace.append(
                    {
                        "event": "contention_triggered_after_observed_drag",
                        "time": time.time(),
                        "observed_value": moved,
                    }
                )
                # Hold the button without emitting further performEdit values,
                # giving the host its best opportunity to take over while the
                # native pointer is still down.
                break
        if not contention_triggered:
            raise RuntimeError("contention automation was not triggered during an observed drag")
        hostoverwrite, _ = a11.wait_for_log(proc, log_path, r"^hostoverwrite frame=[^\n]+", 4)
        hostoverwrite_value_match = re.search(r"value=([0-9.eE+-]+)", hostoverwrite.group(0))
        pre_release_hostoverwrite_value = (
            float(hostoverwrite_value_match.group(1)) if hostoverwrite_value_match else None
        )
        trace.append(
            {
                "event": "contention_envelope_armed_and_host_write_requested_while_held",
                "time": time.time(),
                "hostoverwrite_value": pre_release_hostoverwrite_value,
            }
        )
        a11.xdotool("mouseup", 1)
        a11.xdotool("keyup", "Shift_L")
        trace.append({"event": "contention_drag_release", "time": time.time(), "steps": contention_motion_steps})
        # REAPER keeps the open VST3 editor gesture authoritative while the
        # button is held. The host side of the contention is therefore armed
        # before release, while the observable value takeover is validated by a
        # fresh host readback immediately after release.
        contested = wait_param(proc, log_path, 1, 2, 0.4, 8.0)
        trace.append({"event": "host_contention_value_observed_after_release", "time": time.time(), "value": contested})
        postrelease_token.write_text("ready\n")
        a11.wait_for_log(proc, log_path, r"^postrelease_complete frame=", 4)
        postrelease_text = log_path.read_text(errors="replace")
        postrelease_state = parse_state(postrelease_text, "postrelease_state")
        postrelease_contested = postrelease_state.get((1, 2))
        if postrelease_contested is None or abs(postrelease_contested - 0.4) > TOLERANCE:
            raise RuntimeError(
                f"fresh post-release osc1.pos readback was {postrelease_contested}, expected 0.4"
            )
        trace.append({"event": "host_contention_postrelease_readback", "time": time.time(), "value": postrelease_contested})
        contention_png = work / "after-host-contention.png"
        visual["after_contention"] = a11.capture_window(target["handle"], contention_png)
        visual["after_contention_same_size_crop"] = a11.crop_center(
            contention_png, work / "after-host-contention-same-size-crop.png", 320, 240
        )
        visual["contention_changed_from_postresize_compact"] = (
            visual["after_contention_same_size_crop"]["sha256"]
            != visual["compact_resized_same_size_crop"]["sha256"]
        )

        final_token.write_text("ready\n")
        a11.wait_for_log(proc, log_path, r"^finalsaved frame=", 10)
        a11.wait_for_log(proc, log_path, r"^done$", 15)
        try:
            proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            trace.append({"event": "reaper_terminated_after_final_done", "time": time.time()})
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
        monitor.join(timeout=2)
    except Exception:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)
        raise

    final_text = log_path.read_text(errors="replace")
    appversion = re.search(r"appversion=([^\n]+)", final_text)
    input_project = project_dir / "a12-input-only.RPP"
    final_project = project_dir / "a12-final.RPP"
    if not input_project.exists() or not final_project.exists():
        raise RuntimeError("REAPER did not save both A1.2 projects")

    def invoke_reaper(log_name, extra_env, *args, timeout_seconds=90):
        invocation_env = env.copy()
        invocation_env.update(extra_env)
        with (log_dir / log_name).open("wb") as stdout:
            result = subprocess.run(
                [str(reaper_bin), "-nosplash", "-ignoreerrors", *[str(a) for a in args]],
                stdout=stdout,
                stderr=subprocess.STDOUT,
                env=invocation_env,
                timeout=timeout_seconds,
                check=False,
            )
        if result.returncode != 0:
            raise RuntimeError(f"REAPER invocation {log_name} exited {result.returncode}")

    def render_project(project, destination):
        render_path = render_dir / "a12-input.wav"
        render_path.unlink(missing_ok=True)
        invoke_reaper(f"render-{destination.stem}.stdout.log", {}, "-renderproject", project)
        if not render_path.exists():
            raise RuntimeError(f"offline render was not produced for {project}")
        shutil.copy2(render_path, destination)

    input_render = work / "a12-input-only.wav"
    final_render = work / "a12-final.wav"
    render_project(input_project, input_render)
    render_project(final_project, final_render)

    def open_save(project, stem):
        reopened = project_dir / f"{stem}-reopened.RPP"
        open_log = log_dir / f"{stem}-open-save.lua.log"
        invoke_reaper(
            f"{stem}-open-save.stdout.log",
            {
                "FORGE_A12_OPEN_SAVE_LOG": str(open_log),
                "FORGE_A12_OPEN_SAVE_PROJECT": str(reopened),
            },
            project,
            Path(__file__).with_name("reaper-a12-open-save.lua"),
        )
        if not reopened.exists():
            raise RuntimeError(f"reopened project was not saved for {stem}")
        render = work / f"{stem}-reopened.wav"
        render_project(reopened, render)
        return reopened, render, parse_readback(open_log)

    input_reopened, input_reopened_render, input_readback = open_save(input_project, "a12-input-only")
    final_reopened, final_reopened_render, final_readback = open_save(final_project, "a12-final")

    input_params, input_pcm = a11.wav_data(input_render)
    input_reopened_params, input_reopened_pcm = a11.wav_data(input_reopened_render)
    final_params, final_pcm = a11.wav_data(final_render)
    final_reopened_params, final_reopened_pcm = a11.wav_data(final_reopened_render)

    ready_state = parse_state(final_text, "ready_state")
    final_state = parse_state(final_text, "final_state")
    independent_instance_stable = all(
        abs(ready_state.get((2, index), 999.0) - final_state.get((2, index), -999.0)) <= TOLERANCE
        for _, index, _ in CONTROL_ORDER
    )
    input_readback_correct = all(
        abs(input_readback.get((1, index), 999.0) - input_targets.get(index, expected)) <= TOLERANCE
        for _, index, expected in CONTROL_ORDER
    )
    final_readback_correct = all(
        abs(final_readback.get((1, index), 999.0) - (0.4 if index == 2 else input_targets.get(index, expected))) <= TOLERANCE
        for _, index, expected in CONTROL_ORDER
    )
    input_lane2_readback_correct = all(
        abs(input_readback.get((2, index), 999.0) - ready_state.get((2, index), -999.0)) <= TOLERANCE
        for _, index, _ in CONTROL_ORDER
    )
    final_lane2_readback_correct = all(
        abs(final_readback.get((2, index), 999.0) - ready_state.get((2, index), -999.0)) <= TOLERANCE
        for _, index, _ in CONTROL_ORDER
    )

    comparisons = {
        "input_reopened_params_equal": input_params == input_reopened_params,
        "input_reopened_pcm_byte_equal": input_pcm == input_reopened_pcm,
        "final_reopened_params_equal": final_params == final_reopened_params,
        "final_reopened_pcm_byte_equal": final_pcm == final_reopened_pcm,
        "input_final_params_equal": input_params == final_params,
        "input_final_pcm_changed": input_pcm != final_pcm,
        "input_nonzero": any(input_pcm),
        "final_nonzero": any(final_pcm),
        "input_pcm_stats": a11.pcm24_stats(input_pcm),
        "final_pcm_stats": a11.pcm24_stats(final_pcm),
        "independent_instance_stable": independent_instance_stable,
        "input_reopened_scalar_readback_correct": input_readback_correct,
        "final_reopened_scalar_readback_correct": final_readback_correct,
        "input_reopened_lane2_readback_correct": input_lane2_readback_correct,
        "final_reopened_lane2_readback_correct": final_lane2_readback_correct,
    }

    passed = all(
        [
            comparisons["input_reopened_params_equal"],
            comparisons["input_reopened_pcm_byte_equal"],
            comparisons["final_reopened_params_equal"],
            comparisons["final_reopened_pcm_byte_equal"],
            comparisons["input_final_pcm_changed"],
            comparisons["input_nonzero"],
            comparisons["final_nonzero"],
            comparisons["independent_instance_stable"],
            comparisons["input_reopened_scalar_readback_correct"],
            comparisons["final_reopened_scalar_readback_correct"],
            comparisons["input_reopened_lane2_readback_correct"],
            comparisons["final_reopened_lane2_readback_correct"],
            visual["input_changed_from_initial"],
            visual["compact_expanded_changed"],
            visual["contention_changed_from_postresize_compact"],
            "editor_reopened_during_playback open=true playstate=1" in final_text,
            "automationoverwrite" in final_text,
            "hostoverwrite" in final_text,
        ]
    )
    report = {
        "status": "passed" if passed else "failed",
        "host": {
            "name": "REAPER",
            "version": appversion.group(1) if appversion else "unknown",
            "kind": "real third-party Linux VST3 host",
            "input_boundary": "scripted XTEST pointer events delivered through the real host and plugin native X11 run-loop bridge",
            "audio_boundary": "Dummy/realtime playback exercise plus offline renders; no acoustic audio hardware output is claimed",
        },
        "package_binary_sha256": a11.sha256(Path(args.bundle) / "Contents" / "x86_64-linux" / "Forge.so"),
        "target": target,
        "control_order": [
            {
                "key": key,
                "parameter_index": index,
                "input_target": input_targets.get(index, expected),
                "requested_target": expected,
            }
            for key, index, expected in CONTROL_ORDER
        ],
        "trace": trace,
        "host_parameter_samples": {
            f"lane{lane}_param{index}": values
            for (lane, index), values in sorted(parse_param_samples(final_text).items())
        },
        "canonical_gesture_balance": {
            "synthetic_unit_evidence": "cargo test editor_native_all_stable_scalar_ids_have_balanced_commit_and_cancel_gestures and scalar_active_reverse_time_ramp_is_authoritative_and_sample_accurate",
            "balanced_sequence": ["beginEdit", "performEdit", "performEdit", "endEdit"],
        },
        "comparisons": comparisons,
        "contention_evidence": {
            "envelope_armed_while_held": any(
                event.get("event") == "contention_envelope_armed_and_host_write_requested_while_held"
                for event in trace
            ),
            "observed_drag_steps_before_release": next(
                (event.get("steps") for event in trace if event.get("event") == "contention_drag_release"),
                0,
            ),
            "pre_release_hostoverwrite_value": pre_release_hostoverwrite_value,
            "value_takeover_before_release": pre_release_hostoverwrite_value is not None
            and abs(pre_release_hostoverwrite_value - 0.4) <= TOLERANCE,
            "postrelease_value": postrelease_contested,
            "boundary": "REAPER keeps the open VST3 editor gesture authoritative while the button is held; the envelope/host write is armed before release and the .40 takeover is read back freshly after release.",
        },
        "postrelease_state": {
            f"lane{lane}_param{index}": value
            for (lane, index), value in sorted(parse_state(final_text, "postrelease_state").items())
        },
        "reopened_readback": {
            "input": {
                f"track{track}_param{index}": value
                for (track, index), value in sorted(input_readback.items())
            },
            "final": {
                f"track{track}_param{index}": value
                for (track, index), value in sorted(final_readback.items())
            },
        },
        "visual": visual,
        "performance": samples,
        "artifacts": {
            "input_project": str(input_project),
            "final_project": str(final_project),
            "input_reopened_project": str(input_reopened),
            "final_reopened_project": str(final_reopened),
            "input_render": str(input_render),
            "input_reopened_render": str(input_reopened_render),
            "final_render": str(final_render),
            "final_reopened_render": str(final_reopened_render),
            "lua_log": str(log_path),
            "stdout_log": str(stdout_path),
        },
        "limitations": [
            "XTEST input is scripted synthetic input at the X server boundary, though it uses the real host/editor path rather than direct plugin calls.",
            "Realtime playback uses REAPER's dummy/null-capable Linux audio configuration in the isolated portable instance; no acoustic monitoring or hardware-device validation is claimed.",
            "Windows native paint/input remains a no-op in this checkpoint and is not claimed as validated.",
        ],
    }
    output.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({"status": report["status"], "output": str(output)}, indent=2))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
