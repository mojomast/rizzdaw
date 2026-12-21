#!/usr/bin/env python3
"""Validate the A1.1 visible osc1.pos control in the real REAPER Linux host.

The harness uses scripted XTEST pointer input against the actual packaged VST3
editor while REAPER is playing a MIDI item. It then saves the project, reopens
and re-saves it, and compares offline renders. XTEST events are synthetic at
the X server boundary but are delivered through the real REAPER/VST3 host and
the plugin's native X11/run-loop input path; this is not a unit-test substitute.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import threading
import time
import wave

OSC1_POS_INDEX = 2
TOLERANCE = 1e-6


def run(argv, *, check=True, timeout=20, env=None):
    result = subprocess.run(
        [str(a) for a in argv],
        check=False,
        capture_output=True,
        text=True,
        timeout=timeout,
        env=env,
    )
    if check and result.returncode != 0:
        raise RuntimeError(
            f"{argv[0]} exited {result.returncode}: {result.stderr or result.stdout}"
        )
    return result


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def xdotool(*args):
    return run(["xdotool", *args], timeout=3)


def wait_for_log(proc, log_path, pattern, timeout=10.0):
    deadline = time.monotonic() + timeout
    regex = re.compile(pattern, re.M)
    while time.monotonic() < deadline:
        if log_path.exists():
            text = log_path.read_text(errors="replace")
            match = regex.search(text)
            if match:
                return match, text
        if proc.poll() is not None:
            raise RuntimeError(
                f"REAPER exited with {proc.returncode} before {pattern}: "
                f"{log_path.read_text(errors='replace') if log_path.exists() else 'no Lua log'}"
            )
        time.sleep(0.04)
    raise TimeoutError(f"timed out waiting for {pattern} in {log_path}")


def visible_forge_windows(pid):
    found = run(
        ["xdotool", "search", "--onlyvisible", "--pid", str(pid), "--name", "VST3i: Forge"],
        check=False,
        timeout=3,
    )
    if found.returncode != 0:
        return []
    windows = []
    for item in found.stdout.split():
        name = run(["xdotool", "getwindowname", item], check=False, timeout=3)
        if name.returncode == 0 and "VST3i: Forge" in name.stdout:
            windows.append(int(item))
    return windows


def wait_for_editor_window(pid, timeout=8.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        windows = visible_forge_windows(pid)
        if windows:
            return windows[0]
        time.sleep(0.05)
    raise TimeoutError("timed out waiting for the visible REAPER Forge editor window")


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
        "x11_children": entries,
    }
    target["center_x"] = target["x"] + target["width"] // 2
    target["center_y"] = target["y"] + target["height"] // 2
    return target, tree


def capture_window(handle, output_path):
    run(["import", "-window", str(handle), str(output_path)], timeout=5)
    return {"path": str(output_path), "bytes": output_path.stat().st_size, "sha256": sha256(output_path)}


def crop_center(input_path, output_path, width=180, height=180, center=None):
    from PIL import Image

    with Image.open(input_path) as image:
        center_x, center_y = center or (image.width // 2, image.height // 2)
        left = max(0, center_x - width // 2)
        top = max(0, center_y - height // 2)
        cropped = image.crop((left, top, left + width, top + height))
        cropped.save(output_path)
    return {"path": str(output_path), "bytes": output_path.stat().st_size, "sha256": sha256(output_path)}


def locate_osc1_pos_control(image_path, target):
    """Locate the visible third top-row rotary from its rasterized knob fill.

    The cohesive editor layout intentionally moved the oscillator row away from
    the window center, so the probe must not treat window center as a control
    locator. The fixed-width A1.1 surface presents seven rotary controls in the
    top row; osc1.pos is the third, 84 logical px left of center. Native X11
    rasterization uses a flat knob-fill color, which lets the harness find the
    actual visible control center in the captured pixels instead of duplicating
    VM layout geometry.
    """
    from PIL import Image

    knob_fill = (39, 49, 58)
    with Image.open(image_path) as image:
        rgb = image.convert("RGB")
        expected_x = rgb.width // 2 - 84
        candidates = []
        for x in range(max(0, expected_x - 8), min(rgb.width - 1, expected_x + 8) + 1):
            runs = []
            start = None
            for y in range(rgb.height):
                if rgb.getpixel((x, y)) == knob_fill:
                    if start is None:
                        start = y
                elif start is not None:
                    if y - start >= 24:
                        runs.append((start, y - 1))
                    start = None
            if start is not None and rgb.height - start >= 24:
                runs.append((start, rgb.height - 1))
            if runs:
                top, bottom = runs[0]
                candidates.append((top, x, bottom))

    if not candidates:
        raise RuntimeError("visible osc1.pos rotary fill was not found in editor capture")
    top, local_x, bottom = min(candidates)
    local_y = (top + bottom) // 2
    return {
        "x": target["x"] + local_x,
        "y": target["y"] + local_y,
        "image_x": local_x,
        "image_y": local_y,
        "fill_run": [top, bottom],
    }


def read_rss_kib(pid):
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1])
    except OSError:
        pass
    return 0


def monitor_process(proc, samples):
    start = time.monotonic()
    while proc.poll() is None:
        samples["peak_rss_kib"] = max(samples["peak_rss_kib"], read_rss_kib(proc.pid))
        time.sleep(0.1)
    samples["wall_seconds"] = time.monotonic() - start


def wav_data(path):
    with wave.open(str(path), "rb") as wav:
        params = wav.getparams()
        data = wav.readframes(wav.getnframes())
    return params, data


def pcm24_stats(data):
    peak = 0
    nonzero = 0
    for offset in range(0, len(data) - 2, 3):
        value = int.from_bytes(data[offset : offset + 3], "little", signed=False)
        if value & 0x800000:
            value -= 0x1000000
        peak = max(peak, abs(value))
        nonzero += int(value != 0)
    return {"peak24": peak, "nonzero_samples": nonzero}


def parse_lua_values(text):
    samples = []
    for line in text.splitlines():
        match = re.match(r"param2 frame=(\d+) value=([0-9.eE+-]+)", line)
        if match:
            samples.append({"frame": int(match.group(1)), "value": float(match.group(2))})
    return samples


def prepare_isolated_reaper(reaper_input, work):
    reaper_input = Path(reaper_input).resolve()
    source_dir = reaper_input.parent
    portable = work / "reaper-portable"
    shutil.copytree(source_dir, portable)
    binary = portable / reaper_input.name
    ini = portable / "reaper.ini"
    ini.write_text(
        "[audioconfig]\n"
        "audiodev=dummy\n"
        "mode=0\n"
        "[reaper]\n"
        "audiocfgopen=0\n"
        "renderclosewhendone=4\n"
    )
    return binary


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--reaper", required=True, help="REAPER executable")
    parser.add_argument("--bundle", required=True, help="packaged Forge.vst3 bundle")
    parser.add_argument("--output", required=True, help="JSON report path")
    args = parser.parse_args()

    output = Path(args.output).resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    work = output.parent / f"reaper-a11-{os.getpid()}"
    if work.exists():
        shutil.rmtree(work)
    (home := work / "home").mkdir(parents=True)
    (home / ".vst3").mkdir()
    (render_dir := work / "render").mkdir()
    (project_dir := work / "projects").mkdir()
    (log_dir := work / "logs").mkdir()
    shutil.copytree(Path(args.bundle).resolve(), home / ".vst3" / "Forge.vst3")
    reaper_bin = prepare_isolated_reaper(args.reaper, work)

    env = os.environ.copy()
    env.update(
        {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "FORGE_A11_LOG": str(log_dir / "a11.lua.log"),
            "FORGE_A11_PROJECT": str(project_dir / "a11-input.RPP"),
            "FORGE_A11_RENDER_DIR": str(render_dir),
            "FORGE_A11_RENDER_PATTERN": "a11-input",
        }
    )
    if not env.get("DISPLAY"):
        raise RuntimeError("DISPLAY is not set; interactive X11 validation cannot run")

    lua = Path(__file__).with_name("reaper-a11-osc1.lua")
    stdout_path = log_dir / "a11.stdout.log"
    with stdout_path.open("wb") as stdout:
        proc = subprocess.Popen(
            [str(reaper_bin), "-nosplash", "-ignoreerrors", "-new", str(lua)],
            stdout=stdout,
            stderr=subprocess.STDOUT,
            env=env,
        )

    samples = {"peak_rss_kib": 0, "wall_seconds": 0.0}
    monitor = threading.Thread(target=monitor_process, args=(proc, samples), daemon=True)
    monitor.start()
    trace = []

    try:
        log_path = log_dir / "a11.lua.log"
        wait_for_log(proc, log_path, r"^playback_started state=1", 15)
        trace.append({"event": "playback_started", "time": time.time()})
        wait_for_log(proc, log_path, r"^editor_reopened_during_playback open=true playstate=1", 15)
        trace.append({"event": "editor_reopened_during_playback", "time": time.time()})
        window = wait_for_editor_window(proc.pid)
        target, tree = parse_window_target(window)
        (log_dir / "editor-tree.txt").write_text(tree)
        capture_handle = target["handle"]
        time.sleep(0.4)
        initial_png = work / "initial.png"
        initial = capture_window(capture_handle, initial_png)
        control_probe = locate_osc1_pos_control(initial_png, {"x": 0, "y": 0})
        crop_control_center = (control_probe["image_x"], control_probe["image_y"])
        initial_crop = crop_center(
            initial_png,
            work / "initial-control-crop.png",
            center=crop_control_center,
        )

        initial_value = 0.5
        text = log_path.read_text(errors="replace")
        ready = re.search(r"ready frame=\d+ open=true param2=([0-9.eE+-]+)", text)
        if ready:
            initial_value = float(ready.group(1))
        drag_pixels = round((0.62 - initial_value) * 1800.0)
        control = dict(control_probe)
        control["x"] += target["x"]
        control["y"] += target["y"]
        x = control["x"]
        y = control["y"]
        trace.append(
            {
                "event": "fine_drag_begin",
                "time": time.time(),
                "x": x,
                "y": y,
                "control_locator": control,
                "initial_value": initial_value,
                "target_value": 0.62,
                "target_pixels_up": drag_pixels,
            }
        )
        xdotool("mousemove", x, y)
        time.sleep(0.05)
        xdotool("keydown", "Shift_L")
        time.sleep(0.03)
        xdotool("mousedown", 1)
        steps = 24
        for step in range(1, steps + 1):
            travel = round(drag_pixels * step / steps)
            xdotool("mousemove", x, y - travel)
            time.sleep(0.018)
        xdotool("mouseup", 1)
        xdotool("keyup", "Shift_L")
        trace.append({"event": "fine_drag_release", "time": time.time(), "steps": steps})

        deadline = time.monotonic() + 6.0
        reached = False
        while time.monotonic() < deadline:
            text = log_path.read_text(errors="replace")
            values = parse_lua_values(text)
            if values and abs(values[-1]["value"] - 0.62) <= TOLERANCE:
                reached = True
                break
            time.sleep(0.05)
        if not reached:
            raise RuntimeError(f"osc1.pos did not reach 0.62; samples={values}")
        trace.append({"event": "host_observed_input_062", "time": time.time(), "value": values[-1]["value"]})
        input_png = work / "after-input-062.png"
        input_shot = capture_window(capture_handle, input_png)
        input_crop = crop_center(input_png, work / "after-input-062-control-crop.png", center=crop_control_center)

        wait_for_log(proc, log_path, r"^hostmove frame=\d+ value=0\.4", 25)
        time.sleep(0.25)
        trace.append({"event": "hostmove_040_observed", "time": time.time()})
        hostmove_png = work / "hostmove-040.png"
        hostmove_shot = capture_window(capture_handle, hostmove_png)
        hostmove_crop = crop_center(hostmove_png, work / "hostmove-040-control-crop.png", center=crop_control_center)

        wait_for_log(proc, log_path, r"^hostreturn frame=\d+ value=0\.62", 25)
        time.sleep(0.25)
        trace.append({"event": "hostreturn_062_observed", "time": time.time()})
        return_png = work / "hostreturn-062.png"
        return_shot = capture_window(capture_handle, return_png)
        return_crop = crop_center(return_png, work / "hostreturn-062-control-crop.png", center=crop_control_center)

        wait_for_log(proc, log_path, r"^saved frame=\d+ param2=0\.62", 25)
        wait_for_log(proc, log_path, r"^done$", 15)
        try:
            proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            trace.append({"event": "reaper_terminated_after_saved_done", "time": time.time()})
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
    lua_samples = parse_lua_values(final_text)
    appversion = re.search(r"appversion=([^\n]+)", final_text)
    saved_project = project_dir / "a11-input.RPP"
    if not saved_project.exists():
        raise RuntimeError("REAPER did not save the interactive project")

    def invoke_reaper(log_name, extra_env, *args, timeout_seconds=60):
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

    first_render = render_dir / "a11-input.wav"
    if first_render.exists():
        first_render.unlink()
    invoke_reaper("render-first.stdout.log", {}, "-renderproject", saved_project)
    if not first_render.exists():
        raise RuntimeError("first offline render was not produced")
    saved_render = work / "a11-input-saved.wav"
    shutil.copy2(first_render, saved_render)

    reopened_project = project_dir / "a11-reopened.RPP"
    invoke_reaper(
        "open-save.stdout.log",
        {
            "FORGE_OPEN_SAVE_LOG": str(log_dir / "open-save.lua.log"),
            "FORGE_OPEN_SAVE_PROJECT": str(reopened_project),
            "FORGE_RECOVER_PROGRAM": "",
        },
        saved_project,
        Path(__file__).with_name("reaper-open-save.lua"),
    )
    if not reopened_project.exists():
        raise RuntimeError("reopened project was not saved")
    first_render.unlink(missing_ok=True)
    invoke_reaper("render-reopened.stdout.log", {}, "-renderproject", reopened_project)
    if not first_render.exists():
        raise RuntimeError("reopened offline render was not produced")
    reopened_render = work / "a11-input-reopened.wav"
    shutil.copy2(first_render, reopened_render)

    build_log = log_dir / "default-build.lua.log"
    default_project = project_dir / "a11-default.RPP"
    invoke_reaper(
        "default-build.stdout.log",
        {
            "FORGE_BUILD_LOG": str(build_log),
            "FORGE_PROJECT": str(default_project),
            "FORGE_RENDER_DIR": str(render_dir),
            "FORGE_RENDER_PATTERN": "a11-default",
            "FORGE_CUTOFF": "",
            "FORGE_PROGRAM": "",
            "FORGE_PROGRAM_AUTOMATION": "",
            "FORGE_SCALAR_DIRECT": "",
            "FORGE_SCALAR_AUTOMATION": "",
            "FORGE_PITCHBEND_DIRECT": "",
            "FORGE_MIDI_PITCHBEND": "",
            "FORGE_MIDI_PERFORMANCE": "",
            "FORGE_NOTE_LENGTH_PPQ": "",
            "FORGE_MIDI_LIFECYCLE": "",
            "FORGE_RENDER_SRATE": "",
            "FORGE_VST3_PRESET": "",
        },
        "-new",
        Path(__file__).with_name("reaper-build-project.lua"),
    )
    default_render = render_dir / "a11-default.wav"
    default_render.unlink(missing_ok=True)
    invoke_reaper("render-default.stdout.log", {}, "-renderproject", default_project)
    if not default_render.exists():
        raise RuntimeError("default reference render was not produced")

    saved_params, saved_pcm = wav_data(saved_render)
    reopened_params, reopened_pcm = wav_data(reopened_render)
    default_params, default_pcm = wav_data(default_render)
    comparisons = {
        "saved_reopened_params_equal": saved_params == reopened_params,
        "saved_reopened_pcm_byte_equal": saved_pcm == reopened_pcm,
        "input_default_params_equal": saved_params == default_params,
        "input_default_pcm_changed": saved_pcm != default_pcm,
        "input_nonzero": any(saved_pcm),
        "default_nonzero": any(default_pcm),
        "input_pcm_stats": pcm24_stats(saved_pcm),
        "default_pcm_stats": pcm24_stats(default_pcm),
    }

    visual = {
        "initial": initial,
        "initial_crop": initial_crop,
        "after_input": input_shot,
        "after_input_crop": input_crop,
        "hostmove": hostmove_shot,
        "hostmove_crop": hostmove_crop,
        "hostreturn": return_shot,
        "hostreturn_crop": return_crop,
        "input_changed_from_initial": input_crop["sha256"] != initial_crop["sha256"],
        "hostmove_changed_from_input": hostmove_crop["sha256"] != input_crop["sha256"],
        "hostreturn_changed_from_hostmove": return_crop["sha256"] != hostmove_crop["sha256"],
    }

    passed = all(
        [
            comparisons["saved_reopened_params_equal"],
            comparisons["saved_reopened_pcm_byte_equal"],
            comparisons["input_default_params_equal"],
            comparisons["input_default_pcm_changed"],
            comparisons["input_nonzero"],
            comparisons["default_nonzero"],
            visual["input_changed_from_initial"],
            visual["hostmove_changed_from_input"],
            visual["hostreturn_changed_from_hostmove"],
            "editor_reopened_during_playback open=true playstate=1" in final_text,
            "playback_started state=1" in final_text,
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
        "package_binary_sha256": sha256(Path(args.bundle) / "Contents" / "x86_64-linux" / "Forge.so"),
        "target": target,
        "trace": trace,
        "host_parameter_samples": lua_samples,
        "canonical_gesture_balance": {
            "synthetic_unit_evidence": "cargo test editor_binding_forwards_osc1_pos_gestures_to_host_handler and scalar_exact_host_echo_does_not_invalidate_cumulative_drag",
            "stable_parameter_id": "0x46470003",
            "balanced_sequence": ["beginEdit", "performEdit", "performEdit", "endEdit"],
        },
        "comparisons": comparisons,
        "visual": visual,
        "performance": samples,
        "artifacts": {
            "saved_project": str(saved_project),
            "reopened_project": str(reopened_project),
            "saved_render": str(saved_render),
            "reopened_render": str(reopened_render),
            "default_render": str(default_render),
            "lua_log": str(log_path),
            "stdout_log": str(stdout_path),
        },
        "limitations": [
            "XTEST input is scripted synthetic input at the X server boundary, though it uses the real host/editor path rather than direct plugin calls.",
            "Realtime playback uses REAPER's dummy/null-capable Linux audio configuration in the isolated portable instance; no acoustic monitoring or hardware-device validation is claimed.",
            "The first Linux X11 backend estimates text width because core X11 GC text rendering exposes no exact font metrics in this minimal adapter.",
            "Windows native paint/input remains a no-op in this checkpoint and is not claimed as validated.",
        ],
    }
    output.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({"status": report["status"], "output": str(output)}, indent=2))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
