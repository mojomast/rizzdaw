#!/usr/bin/env python3
"""Validate the Forge factory browser in the real REAPER Linux VST3 host.

XTEST input is synthetic at the X server boundary, but it passes through the
real REAPER host, the packaged VST3 and Forge's native X11/run-loop editor.
"""

import argparse
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import threading
import time

A12_PATH = Path(__file__).with_name("reaper-a12-scalars.py")
spec = importlib.util.spec_from_file_location("forge_reaper_a12", A12_PATH)
a12 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(a12)
a11 = a12.a11

TOLERANCE = 1e-6
PROGRAM_INDEX = 13
WOBBLE_PROGRAM = 0.0
RAIN_CHAIN_PROGRAM = 80.0 / 127.0
FLOOD_LOCK_PROGRAM = 1.0 / 127.0


def parse_samples(text):
    samples = {}
    pattern = re.compile(
        r"sample frame=(\d+) lane=(\d+) index=(\d+) value=([0-9.eE+-]+)"
    )
    for frame, lane, index, value in pattern.findall(text):
        samples.setdefault((int(lane), int(index)), []).append(
            {"frame": int(frame), "value": float(value)}
        )
    return samples


def latest_sample(path, lane, index):
    if not path.exists():
        return None
    values = parse_samples(path.read_text(errors="replace")).get((lane, index), [])
    return values[-1]["value"] if values else None


def wait_sample(proc, log_path, lane, index, expected, timeout=8.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = latest_sample(log_path, lane, index)
        if value is not None and abs(value - expected) <= TOLERANCE:
            return value
        if proc.poll() is not None:
            raise RuntimeError(f"REAPER exited {proc.returncode} waiting for lane{lane} param{index}")
        time.sleep(0.04)
    raise TimeoutError(
        f"lane{lane} param{index} did not reach {expected}; latest={latest_sample(log_path, lane, index)}"
    )


def click(x, y):
    a11.xdotool("mousemove", round(x), round(y))
    time.sleep(0.025)
    a11.xdotool("mousedown", 1)
    time.sleep(0.025)
    a11.xdotool("mouseup", 1)


def browser_points(target):
    width = float(target["width"])
    picker_width = 240.0 if width < 540.0 else 360.0 if width >= 900.0 else 300.0
    compact = picker_width < 420.0
    row_height = 26.0 if compact else 30.0
    origin_x = 8.0
    origin_y = 34.0
    search_center = (target["x"] + origin_x + picker_width / 2.0, target["y"] + origin_y + 14.0)
    list_y = origin_y + 32.0
    first_row_y = list_y + 24.0 + row_height / 2.0
    row_center = (target["x"] + origin_x + picker_width / 2.0, target["y"] + first_row_y)
    button_center = (target["x"] + width - 43.0, target["y"] + 15.0)
    return button_center, search_center, row_center


def open_browser(target, trace, label):
    button, _search, _row = browser_points(target)
    trace.append({"event": f"{label}_open_click", "x": button[0], "y": button[1], "time": time.time()})
    click(*button)
    time.sleep(0.25)


def choose_first_query_row(target, query, trace, label, use_enter=False, after_query=None):
    _button, search, row = browser_points(target)
    click(*search)
    time.sleep(0.08)
    a12.a11.xdotool("type", query)
    trace.append({"event": f"{label}_query_typed", "query": query, "time": time.time()})
    time.sleep(0.2)
    if after_query is not None:
        after_query()
    if use_enter:
        a12.a11.xdotool("key", "Return")
        trace.append({"event": f"{label}_return_choose", "time": time.time()})
    else:
        click(*row)
        trace.append({"event": f"{label}_row_click", "x": row[0], "y": row[1], "time": time.time()})
    time.sleep(0.35)


def invoke_reaper(reaper_bin, env, log_dir, log_name, extra_env, *args, timeout_seconds=90):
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


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--reaper", required=True)
    parser.add_argument("--bundle", required=True)
    parser.add_argument("--output", required=True)
    args = parser.parse_args()

    output = Path(args.output).resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    work = output.parent / f"reaper-browser-{os.getpid()}"
    if work.exists():
        shutil.rmtree(work)
    (home := work / "home").mkdir(parents=True)
    (home / ".vst3").mkdir()
    (render_dir := work / "render").mkdir()
    (project_dir := work / "projects").mkdir()
    (log_dir := work / "logs").mkdir()
    shutil.copytree(Path(args.bundle).resolve(), home / ".vst3" / "Forge.vst3")
    xauthority = Path.home() / ".Xauthority"
    if xauthority.exists():
        shutil.copy2(xauthority, home / ".Xauthority")
    reaper_bin = a11.prepare_isolated_reaper(args.reaper, work)

    automation_token = work / "automation-ready"
    save_token = work / "save-ready"
    reopen_token = work / "reopen-ready"
    finish_token = work / "finish-ready"
    final_project = project_dir / "forge-browser-final.RPP"
    env = os.environ.copy()
    env.update(
        {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "FORGE_BROWSER_LOG": str(log_dir / "browser.lua.log"),
            "FORGE_BROWSER_PROJECT": str(final_project),
            "FORGE_BROWSER_RENDER_DIR": str(render_dir),
            "FORGE_BROWSER_RENDER_PATTERN": "forge-browser-final",
            "FORGE_BROWSER_AUTOMATION_READY": str(automation_token),
            "FORGE_BROWSER_SAVE_READY": str(save_token),
            "FORGE_BROWSER_REOPEN_READY": str(reopen_token),
            "FORGE_BROWSER_FINISH_READY": str(finish_token),
        }
    )
    if not env.get("DISPLAY"):
        raise RuntimeError("DISPLAY is not set; interactive X11 validation cannot run")

    lua = Path(__file__).with_name("reaper-browser.lua")
    with (log_dir / "browser.stdout.log").open("wb") as stdout:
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
    log_path = log_dir / "browser.lua.log"

    try:
        a11.wait_for_log(proc, log_path, r"^ready frame=", 20)
        window = a11.wait_for_editor_window(proc.pid)
        target, tree = a12.embedded_plugin_target(window)
        (log_dir / "editor-tree-initial.txt").write_text(tree)
        time.sleep(0.4)
        visual["initial"] = a11.capture_window(target["handle"], work / "01-initial.png")
        initial_program = latest_sample(log_path, 1, PROGRAM_INDEX)
        if initial_program is None or abs(initial_program - WOBBLE_PROGRAM) > TOLERANCE:
            raise RuntimeError(f"instance 1 did not start on Wobble program 0: {initial_program}")
        wait_sample(proc, log_path, 2, PROGRAM_INDEX, FLOOD_LOCK_PROGRAM)

        open_browser(target, trace, "rain")
        visual["browser_open"] = a11.capture_window(target["handle"], work / "02-browser-open.png")
        choose_first_query_row(
            target,
            "rain chain",
            trace,
            "rain",
            use_enter=False,
            after_query=lambda: visual.__setitem__(
                "rain_query",
                a11.capture_window(target["handle"], work / "02b-rain-query.png"),
            ),
        )
        wait_sample(proc, log_path, 1, PROGRAM_INDEX, RAIN_CHAIN_PROGRAM)
        visual["rain_selected"] = a11.capture_window(target["handle"], work / "03-rain-selected.png")
        trace.append({"event": "rain_chain_selected", "program": RAIN_CHAIN_PROGRAM, "time": time.time()})

        initial_osc = latest_sample(log_path, 1, 2)
        if initial_osc is None:
            raise RuntimeError("missing osc1.pos sample before browser edit drag")
        effective_target = a12.drag_control_to(target, 2, initial_osc, 0.62, trace, "osc1_pos_browser_edit")
        observed = wait_sample(proc, log_path, 1, 2, effective_target)
        trace.append({"event": "osc1_pos_edit_observed", "value": observed, "time": time.time()})

        automation_token.write_text("ready\n")
        a11.wait_for_log(proc, log_path, r"^automationwritten frame=", 8)
        wait_sample(proc, log_path, 1, 5, 0.73)
        visual["rain_modified"] = a11.capture_window(target["handle"], work / "04-rain-modified.png")
        trace.append({"event": "host_automation_observed", "parameter": "osc2.level", "value": 0.73, "time": time.time()})

        open_browser(target, trace, "wobble")
        choose_first_query_row(
            target,
            "wobble",
            trace,
            "wobble",
            use_enter=True,
            after_query=lambda: visual.__setitem__(
                "wobble_query",
                a11.capture_window(target["handle"], work / "04b-wobble-query.png"),
            ),
        )
        wait_sample(proc, log_path, 1, PROGRAM_INDEX, WOBBLE_PROGRAM)
        visual["wobble_clean"] = a11.capture_window(target["handle"], work / "05-wobble-clean.png")
        trace.append({"event": "wobble_clean_switch_selected", "time": time.time()})

        save_token.write_text("ready\n")
        a11.wait_for_log(proc, log_path, r"^finalsaved frame=", 8)
        finish_token.write_text("ready\n")
        a11.wait_for_log(proc, log_path, r"^done$", 8)
        try:
            proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            proc.terminate()
            proc.wait(timeout=5)
        monitor.join(timeout=2)

        reopen_log = log_dir / "browser-reopen.lua.log"
        reopen_finish = work / "reopen-finish-ready"
        reopen_env = env.copy()
        reopen_env.update(
            {
                "FORGE_BROWSER_REOPEN_LOG": str(reopen_log),
                "FORGE_BROWSER_REOPEN_FINISH": str(reopen_finish),
            }
        )
        with (log_dir / "browser-reopen.stdout.log").open("wb") as stdout:
            reopen_proc = subprocess.Popen(
                [
                    str(reaper_bin),
                    "-nosplash",
                    "-ignoreerrors",
                    str(final_project),
                    str(Path(__file__).with_name("reaper-browser-reopen.lua")),
                ],
                stdout=stdout,
                stderr=subprocess.STDOUT,
                env=reopen_env,
            )
        try:
            a11.wait_for_log(reopen_proc, reopen_log, r"^reopencomplete frame=", 15)
            time.sleep(0.6)
            reopened_window = a11.wait_for_editor_window(reopen_proc.pid)
            reopened_target, reopened_tree = a12.embedded_plugin_target(reopened_window)
            (log_dir / "editor-tree-reopened.txt").write_text(reopened_tree)
            visual["reopened_clean"] = a11.capture_window(
                reopened_target["handle"], work / "06-reopened-clean.png"
            )
            trace.append({"event": "reopened_editor_captured", "time": time.time()})
            reopen_finish.write_text("ready\n")
            a11.wait_for_log(reopen_proc, reopen_log, r"^reopendone$", 8)
            try:
                reopen_proc.wait(timeout=8)
            except subprocess.TimeoutExpired:
                reopen_proc.terminate()
                reopen_proc.wait(timeout=5)
        except Exception:
            if reopen_proc.poll() is None:
                reopen_proc.kill()
                reopen_proc.wait(timeout=5)
            raise
    except Exception:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)
        raise

    final_text = log_path.read_text(errors="replace")
    reopen_text = reopen_log.read_text(errors="replace")
    ready_state = a12.parse_state(final_text, "ready_state")
    final_state = a12.parse_state(final_text, "final_state")
    reopen_state = a12.parse_state(reopen_text, "reopen_state")
    if not final_project.exists():
        raise RuntimeError("REAPER did not save the final browser project")

    # Render the saved project in two fresh host invocations. Byte equality is
    # deterministic session-recall evidence, not a claim of acoustic output.
    def render_once(destination):
        render_path = render_dir / "forge-browser-final.wav"
        render_path.unlink(missing_ok=True)
        invoke_reaper(reaper_bin, env, log_dir, f"render-{destination.stem}.stdout.log", {}, "-renderproject", final_project)
        if not render_path.exists():
            raise RuntimeError("offline render was not produced")
        shutil.copy2(render_path, destination)

    render_a = work / "render-a.wav"
    render_b = work / "render-b.wav"
    render_once(render_a)
    render_once(render_b)
    params_a, pcm_a = a11.wav_data(render_a)
    params_b, pcm_b = a11.wav_data(render_b)

    lane1_clean_recall = all(
        abs(reopen_state.get((1, index), 999.0) - ready_state.get((1, index), -999.0)) <= TOLERANCE
        for index in range(7)
    )
    lane2_modified_recall = (
        abs(reopen_state.get((2, 2), 999.0) - 0.66) <= TOLERANCE
        and abs(reopen_state.get((2, 5), 999.0) - 0.71) <= TOLERANCE
    )
    lane2_independent_from_lane1 = any(
        abs(reopen_state.get((1, index), 999.0) - reopen_state.get((2, index), -999.0)) > TOLERANCE
        for index in range(7)
    )
    comparisons = {
        "rain_chain_browser_selection_observed": "rain_chain_selected" in [event.get("event") for event in trace],
        "host_automation_observed": any(event.get("event") == "host_automation_observed" for event in trace),
        "wobble_clean_switch_observed": any(event.get("event") == "wobble_clean_switch_selected" for event in trace),
        "lane1_reopened_clean_factory_state": lane1_clean_recall,
        "lane2_reopened_modified_factory_state": lane2_modified_recall,
        "instances_recall_independently": lane2_independent_from_lane1,
        "final_nonzero_audio": any(pcm_a),
        "repeat_reopen_render_params_equal": params_a == params_b,
        "repeat_reopen_render_pcm_byte_equal": pcm_a == pcm_b,
        "reopen_editor_open": "reopeneditoropen=true" in reopen_text,
    }
    passed = all(comparisons.values())
    report = {
        "status": "passed" if passed else "failed",
        "host": {
            "name": "REAPER",
            "version": re.search(r"appversion=([^\n]+)", final_text).group(1) if re.search(r"appversion=([^\n]+)", final_text) else "unknown",
            "kind": "real third-party Linux VST3 host",
            "input_boundary": "scripted XTEST pointer/keyboard events through the real host and native X11 editor",
            "audio_boundary": "offline host renders; no acoustic audio hardware output claimed",
        },
        "package_binary_sha256": a11.sha256(Path(args.bundle) / "Contents" / "x86_64-linux" / "Forge.so"),
        "target": target,
        "trace": trace,
        "host_steps": [
            "open two packaged Forge instances in REAPER",
            "click Presets, focus search, type rain chain, click the single visible row",
            "fine-drag osc1.pos through the native rotary",
            "write host automation osc2.level=0.73",
            "reopen browser, type wobble, press Return to switch back clean",
            "save project, reopen it in-host, reopen editor, capture readbacks",
            "render the recalled project twice in fresh REAPER invocations",
        ],
        "visual": visual,
        "comparisons": comparisons,
        "ready_state": {f"lane{lane}_param{index}": value for (lane, index), value in sorted(ready_state.items())},
        "final_state": {f"lane{lane}_param{index}": value for (lane, index), value in sorted(final_state.items())},
        "reopen_state": {f"lane{lane}_param{index}": value for (lane, index), value in sorted(reopen_state.items())},
        "process": samples,
        "artifacts": {
            "workdir": str(work),
            "project": str(final_project),
            "render_a": str(render_a),
            "render_b": str(render_b),
            "lua_log": str(log_path),
        },
    }
    output.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
    print(json.dumps({"status": report["status"], "output": str(output)}, sort_keys=True))
    if not passed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
