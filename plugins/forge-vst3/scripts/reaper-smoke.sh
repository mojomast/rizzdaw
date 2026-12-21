#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
Usage: reaper-smoke.sh /path/to/reaper /path/to/Forge.vst3 [output-dir]

Runs an optional third-party DAW smoke test with an official REAPER Linux
evaluation/installation. REAPER is not downloaded, distributed, or required by
the normal Forge test suite. The script copies the REAPER directory into the
output directory so validation uses an isolated portable configuration and never
modifies the supplied installation.
EOF
}

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  usage
  exit 2
fi

REAPER_INPUT=$1
BUNDLE_INPUT=$2
OUT_INPUT=${3:-reaper-smoke-out}

command -v xvfb-run >/dev/null || { echo "xvfb-run is required" >&2; exit 2; }
command -v xdotool >/dev/null || { echo "xdotool is required for the real-host scale probe" >&2; exit 2; }
command -v xwininfo >/dev/null || { echo "xwininfo is required for the real-host scale probe" >&2; exit 2; }
command -v python3 >/dev/null || { echo "python3 is required" >&2; exit 2; }
[ -x "$REAPER_INPUT" ] || { echo "REAPER binary is not executable: $REAPER_INPUT" >&2; exit 2; }
[ -d "$BUNDLE_INPUT" ] || { echo "Forge.vst3 bundle not found: $BUNDLE_INPUT" >&2; exit 2; }

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
LUA_SCRIPT=$SCRIPT_DIR/reaper-build-project.lua
OPEN_SAVE_SCRIPT=$SCRIPT_DIR/reaper-open-save.lua
OPEN_EDITOR_SCRIPT=$SCRIPT_DIR/reaper-open-editor.lua
SCALE_PROBE_SCRIPT=$SCRIPT_DIR/reaper-scale-probe.sh
LEGACY_PROGRAM_AUTOMATION_FIXTURE=$SCRIPT_DIR/../fixtures/reaper/legacy-program-automation.RPP
[ -f "$LEGACY_PROGRAM_AUTOMATION_FIXTURE" ] || { echo "legacy automation fixture not found: $LEGACY_PROGRAM_AUTOMATION_FIXTURE" >&2; exit 2; }
OUTDIR=$(mkdir -p "$OUT_INPUT" && cd "$OUT_INPUT" && pwd)
RUNDIR=$OUTDIR/.forge-reaper-smoke
if [ -e "$RUNDIR" ] && [ ! -f "$RUNDIR/.forge-reaper-smoke-owned" ]; then
  echo "refusing to remove unowned workspace: $RUNDIR" >&2
  exit 2
fi
rm -rf "$RUNDIR"
mkdir -p "$RUNDIR"
touch "$RUNDIR/.forge-reaper-smoke-owned"
WORK=$RUNDIR/work
HOME_DIR=$WORK/home
RENDER_DIR=$RUNDIR/render
PROJECT_DIR=$RUNDIR/projects
LOG_DIR=$RUNDIR/logs

mkdir -p "$HOME_DIR/.vst3" "$RENDER_DIR" "$PROJECT_DIR" "$LOG_DIR"
cp -a "$BUNDLE_INPUT" "$HOME_DIR/.vst3/Forge.vst3"

REAPER_INPUT_ABS=$(readlink -f "$REAPER_INPUT")
REAPER_DIR=$(dirname "$REAPER_INPUT_ABS")
REAPER_BASE=$(basename "$REAPER_INPUT_ABS")
cp -a "$REAPER_DIR" "$WORK/reaper-portable"
REAPER_BIN=$WORK/reaper-portable/$REAPER_BASE
INI=$WORK/reaper-portable/reaper.ini
if [ -L "$INI" ]; then
  INI_TARGET=$(readlink -f "$INI" || true)
  rm -f "$INI"
  if [ -n "$INI_TARGET" ] && [ -f "$INI_TARGET" ]; then
    cp "$INI_TARGET" "$INI"
  fi
fi
if [ ! -s "$INI" ]; then
  printf '[reaper]\nrenderclosewhendone=4\n' >"$INI"
fi

run_reaper() {
  local logname=$1
  shift
  timeout 60 xvfb-run -a env \
    HOME="$HOME_DIR" \
    XDG_CONFIG_HOME="$HOME_DIR/.config" \
    "$@" >"$LOG_DIR/$logname" 2>&1
}

performance_requested() {
  local value=$1
  local token=$2
  if [ "$value" = all ]; then
    return 0
  fi
  case ",$value," in
    *",$token,"*) return 0 ;;
  esac
  return 1
}

build_project() {
  local name=$1
  local cutoff=$2
  local program=$3
  local program_automation=$4
  local scalar_direct=$5
  local scalar_automation=$6
  local pitchbend_direct=$7
  local midi_pitchbend=$8
  local midi_performance=$9
  local note_length=${10:-}
  local midi_lifecycle=${11:-}
  local render_srate=${12:-}
  local vstpreset=${13:-}
  local project=$PROJECT_DIR/$name.RPP
  local buildlog=$LOG_DIR/$name-build.lua.log
  rm -f "$buildlog" "$project"
  timeout 60 xvfb-run -a env \
    HOME="$HOME_DIR" \
    XDG_CONFIG_HOME="$HOME_DIR/.config" \
    FORGE_BUILD_LOG="$buildlog" \
    FORGE_PROJECT="$project" \
    FORGE_RENDER_DIR="$RENDER_DIR" \
    FORGE_RENDER_PATTERN="$name" \
    FORGE_CUTOFF="$cutoff" \
    FORGE_PROGRAM="$program" \
    FORGE_PROGRAM_AUTOMATION="$program_automation" \
    FORGE_SCALAR_DIRECT="$scalar_direct" \
    FORGE_SCALAR_AUTOMATION="$scalar_automation" \
    FORGE_PITCHBEND_DIRECT="$pitchbend_direct" \
    FORGE_MIDI_PITCHBEND="$midi_pitchbend" \
    FORGE_MIDI_PERFORMANCE="$midi_performance" \
    FORGE_NOTE_LENGTH_PPQ="$note_length" \
    FORGE_MIDI_LIFECYCLE="$midi_lifecycle" \
    FORGE_RENDER_SRATE="$render_srate" \
    FORGE_VST3_PRESET="$vstpreset" \
    "$REAPER_BIN" -nosplash -ignoreerrors -new "$LUA_SCRIPT" \
    >"$LOG_DIR/$name-build.stdout.log" 2>&1
  grep -q '^saved$' "$buildlog"
  grep -q '^fxname=VST3i: Forge (RizzDAW)' "$buildlog"
  if [ -n "$program_automation" ]; then
    grep -q '^programenvelope=false$' "$buildlog"
    if grep -q '^insertenv13=true$' "$buildlog"; then
      echo "factory-program automation envelope unexpectedly exposed" >&2
      exit 1
    fi
  fi
  if [ -n "$scalar_automation" ]; then
    for parameter in 0 1 2 3 4 5 6; do
      grep -q "^scalarenvelope${parameter}=true$" "$buildlog"
      grep -q "^insertenv${parameter}=true$" "$buildlog"
    done
  fi
  if [ -n "$pitchbend_direct" ]; then
    grep -q "^setparam9=true value=${pitchbend_direct}$" "$buildlog"
    grep -q "^getparam9 value=${pitchbend_direct}" "$buildlog"
  fi
  if [ -n "$midi_pitchbend" ]; then
    grep -q "^insertpitchbend=true value=${midi_pitchbend} " "$buildlog"
  fi
  if performance_requested "$midi_performance" wheel; then
    grep -q '^insertmodwheel=true$' "$buildlog"
  fi
  if performance_requested "$midi_performance" pressure; then
    grep -q '^insertpressure=true$' "$buildlog"
  fi
  if performance_requested "$midi_performance" sustain; then
    grep -q '^insertsustain=true$' "$buildlog"
  fi
  if [ "$midi_lifecycle" = allnotes ]; then
    grep -q '^insertallnotesoff=true$' "$buildlog"
  fi
  if [ "$midi_lifecycle" = allsound ]; then
    grep -q '^insertallsoundoff=true$' "$buildlog"
  fi
  if [ -n "$note_length" ]; then
    grep -q "^insertnote=true lengthppq=${note_length}$" "$buildlog"
  fi
  if [ -n "$render_srate" ]; then
    grep -q "^rendersrate=${render_srate}$" "$buildlog"
  fi
  if [ -n "$vstpreset" ]; then
    grep -q '^setvstpreset=true$' "$buildlog"
    grep -q '^getvstpreset=true ' "$buildlog"
    grep -q '^vstpresetparam0 value=' "$buildlog"
    grep -q '^vstpresetparam13 value=' "$buildlog"
  fi
}

open_save_project() {
  local name=$1
  local input_project=$2
  local recover_program=$3
  local output_project=$PROJECT_DIR/$name.RPP
  local log=$LOG_DIR/$name-open-save.lua.log
  rm -f "$output_project" "$log"
  timeout 60 xvfb-run -a env \
    HOME="$HOME_DIR" \
    XDG_CONFIG_HOME="$HOME_DIR/.config" \
    FORGE_OPEN_SAVE_LOG="$log" \
    FORGE_OPEN_SAVE_PROJECT="$output_project" \
    FORGE_RECOVER_PROGRAM="$recover_program" \
    "$REAPER_BIN" -nosplash -ignoreerrors "$input_project" "$OPEN_SAVE_SCRIPT" \
    >"$LOG_DIR/$name-open-save.stdout.log" 2>&1
  grep -q '^saved$' "$log"
  [ -f "$output_project" ]
}

set_reaper_ui_scale() {
  python3 - "$INI" "$1" <<'PY'
import re
import sys
from pathlib import Path

path = Path(sys.argv[1])
scale = sys.argv[2]
text = path.read_text() if path.exists() else '[.swell]\n'
if re.search(r'^ui_scale=', text, re.M):
    text = re.sub(r'^ui_scale=.*$', f'ui_scale={scale}', text, count=1, flags=re.M)
elif '[.swell]' in text:
    text = text.replace('[.swell]', f'[.swell]\nui_scale={scale}', 1)
else:
    text = '[.swell]\n' + f'ui_scale={scale}\n' + text
if re.search(r'^ui_scale_auto=', text, re.M):
    text = re.sub(r'^ui_scale_auto=.*$', 'ui_scale_auto=0', text, count=1, flags=re.M)
elif '[.swell]' in text:
    text = text.replace('[.swell]', '[.swell]\nui_scale_auto=0', 1)
path.write_text(text)
PY
}

scale_probe() {
  local label=$1
  local scale=$2
  local lua_log=$LOG_DIR/scale-$label-open-editor.lua.log
  local geometry=$LOG_DIR/scale-$label.geometry
  rm -f "$lua_log" "$geometry" "$geometry.stdout"
  set_reaper_ui_scale "$scale"
  timeout 45 xvfb-run -a -s '-screen 0 1920x1200x24' env \
    HOME="$HOME_DIR" \
    XDG_CONFIG_HOME="$HOME_DIR/.config" \
    REAPER_BIN="$REAPER_BIN" \
    OPEN_EDITOR_SCRIPT="$OPEN_EDITOR_SCRIPT" \
    LUA_LOG="$lua_log" \
    GEOMETRY_LOG="$geometry" \
    FORGE_OPEN_EDITOR_LOG="$lua_log" \
    FORGE_OPEN_EDITOR_SHOW_MODE=3 \
    "$SCALE_PROBE_SCRIPT" \
    >"$LOG_DIR/scale-$label-probe.stdout.log" 2>&1
  grep -q '^ready .*open=true' "$lua_log"
  grep -q '^width=[0-9]' "$geometry"
  grep -q '^height=[0-9]' "$geometry"
}

build_project default '' '' '' '' '' '' '' ''
build_project altered '0.9' '' '' '' '' '' '' ''
build_project host-program '' '0.6299212598425197' '' '' '' '' '' ''
build_project host-program-automation '' '' '0.6299212598425197' '' '' '' '' ''
SCALAR_MATRIX_VALUES='0.9,0.75,0.62,0.58,0.77,0.66,0.44'
build_project cutoff-direct '' '' '' "$SCALAR_MATRIX_VALUES" '' '' '' ''
build_project cutoff-automation '' '' '' '' "$SCALAR_MATRIX_VALUES" '' '' ''
build_project pitchbend-direct '' '' '' '' '' '1.0' '' ''
build_project midi-pitchbend '' '' '' '' '' '' '16383' ''
build_project pitchbend-min-direct '' '' '' '' '' '0.0' '' ''
build_project midi-pitchbend-min '' '' '' '' '' '' '0' ''
build_project performance-direct-base '' '' '' '' '' '' '' ''
build_project midi-performance-base '' '' '' '' '' '' '' 'all'
build_project midi-wheel-base '' '' '' '' '' '' '' 'wheel'
build_project midi-pressure-base '' '' '' '' '' '' '' 'pressure'
build_project midi-sustain-base '' '' '' '' '' '' '' 'sustain'
build_project allnotes-reference '' '' '' '' '' '' '' '' '480' ''
build_project midi-allnotes '' '' '' '' '' '' '' '' '' 'allnotes'
build_project midi-allsound '' '' '' '' '' '' '' '' '' 'allsound'
build_project sample-rate-44100 '' '' '' '' '' '' '' '' '' '' '44100'
build_project sample-rate-96000 '' '' '' '' '' '' '' '' '' '' '96000'
build_project sample-rate-88200 '' '' '' '' '' '' '' '' '' '' '88200'
build_project sample-rate-192000 '' '' '' '' '' '' '' '' '' '' '192000'
build_project vstpreset-rain '' '' '' '' '' '' '' '' '' '' '' "$SCRIPT_DIR/../fixtures/preset-exchange/rain-chain-linux.vstpreset"
build_project vstpreset-flood '' '' '' '' '' '' '' '' '' '' '' "$SCRIPT_DIR/../fixtures/preset-exchange/flood-lock-legacy-linux.vstpreset"

python3 - "$PROJECT_DIR/default.RPP" \
  "$SCRIPT_DIR/../fixtures/portable-state/states/presets/exact/001-flood-lock.json" \
  "$SCRIPT_DIR/../fixtures/portable-state/states/presets/legacy/001-flood-lock.json" \
  "$SCRIPT_DIR/../fixtures/portable-state/states/presets/exact/080-rain-chain.json" \
  "$PROJECT_DIR" "$RENDER_DIR" "$LEGACY_PROGRAM_AUTOMATION_FIXTURE" <<'PY'
import base64
import json
import re
import struct
import sys
from pathlib import Path

source_project = Path(sys.argv[1])
exact_fixture = Path(sys.argv[2])
legacy_fixture = Path(sys.argv[3])
rain_exact_fixture = Path(sys.argv[4])
project_dir = Path(sys.argv[5])
render_dir = Path(sys.argv[6])
legacy_program_automation_fixture = Path(sys.argv[7])
source_lines = source_project.read_text().splitlines()


def chunk_token(line):
    token = line.strip()
    if line.startswith("        ") and re.fullmatch(r"[A-Za-z0-9+/=]+", token):
        return token
    return None


def extract_state_chunk(lines):
    in_vst = False
    chunks = []
    for line in lines:
        if '<VST "VST3i: Forge' in line:
            in_vst = True
            continue
        if in_vst:
            token = chunk_token(line)
            if token is not None:
                chunks.append(token)
            elif chunks:
                break
    if not chunks:
        raise SystemExit("Forge VST state chunk not found")
    return b"".join(base64.b64decode(chunk) for chunk in chunks)


def validate_container_template(template):
    # REAPER stores the component and controller IBStream payloads in one
    # length-prefixed VST3 chunk. Derive the host-version-specific header and
    # trailing framing from the project REAPER just saved, then validate the
    # duplicated-payload shape before replacing only the bare shared JSON.
    if len(template) < 60:
        raise SystemExit("Forge VST state template is too short")
    state_len, first_flag = struct.unpack_from("<II", template, 44)
    second_len_pos = 52 + state_len
    if state_len == 0 or second_len_pos + 8 > len(template):
        raise SystemExit("Forge VST state template has invalid first state length")
    second_len, second_flag = struct.unpack_from("<II", template, second_len_pos)
    first_state = template[52:second_len_pos]
    second_state_pos = second_len_pos + 8
    second_state_end = second_state_pos + second_len
    if second_state_end > len(template):
        raise SystemExit("Forge VST state template has invalid second state length")
    second_state = template[second_state_pos:second_state_end]
    if (
        first_flag != 1
        or second_flag != 0
        or state_len != second_len
        or first_state != second_state
    ):
        raise SystemExit("Forge VST state template does not duplicate component/controller state")
    return template[:44], template[second_state_end:]


template = extract_state_chunk(source_lines)
template_header, template_tail = validate_container_template(template)


def vst3_project_state(state):
    header = bytearray(template_header)
    struct.pack_into("<I", header, 32, len(state) * 2 + 16)
    return (
        bytes(header)
        + struct.pack("<II", len(state), 1)
        + state
        + struct.pack("<II", len(state), 0)
        + state
        + template_tail
    )


def encoded_lines(raw):
    lines = []
    offset = 0
    first = True
    while offset < len(raw):
        width = 44 if first else 96
        chunk = raw[offset : offset + width]
        lines.append(base64.b64encode(chunk).decode("ascii"))
        offset += len(chunk)
        first = False
    return lines


def write_state_project(fixture, name, base_lines=None):
    state = bytes(fixture) if isinstance(fixture, (bytes, bytearray)) else fixture.read_bytes()
    replacement = encoded_lines(vst3_project_state(state))
    output = []
    in_chunks = False
    replaced = False
    removed = 0
    lines = source_lines if base_lines is None else base_lines
    for line in lines:
        if '<VST "VST3i: Forge' in line:
            if replaced:
                raise SystemExit("expected exactly one Forge VST state chunk")
            output.append(line)
            output.extend("        " + chunk for chunk in replacement)
            in_chunks = True
            replaced = True
            continue
        if in_chunks:
            if chunk_token(line) is not None:
                removed += 1
                continue
            in_chunks = False
        output.append(line)
    if not replaced or removed == 0:
        raise SystemExit("Forge VST state chunk was not replaced")
    text = "\n".join(output) + "\n"
    render_file = (render_dir / f"{name}.wav").as_posix()
    text = re.sub(r'RENDER_FILE "[^"]*"', f'RENDER_FILE "{render_file}"', text, count=1)
    (project_dir / f"{name}.RPP").write_text(text)


write_state_project(exact_fixture, "exact-state")
write_state_project(legacy_fixture, "legacy-state")
write_state_project(rain_exact_fixture, "exact-rain-state")


def compact_json(value):
    return json.dumps(value, separators=(",", ":"))


exact_state_bytes = exact_fixture.read_bytes()
exact_state_json = json.loads(exact_state_bytes)
future_state = json.loads(compact_json(exact_state_json))
future_state["version"] = 2
mismatched_recipe_state = json.loads(compact_json(exact_state_json))
mismatched_recipe_state["recipes"]["osc1"]["revision"] = 2
write_state_project(b'{"version":', "invalid-malformed-state")
write_state_project(compact_json(future_state).encode(), "invalid-future-state")
write_state_project(
    exact_state_bytes.replace(b"{", b'{"version":1,', 1),
    "invalid-duplicate-key-state",
)
write_state_project(compact_json(mismatched_recipe_state).encode(), "invalid-recipe-mismatch-state")

performance_state = json.loads(exact_fixture.read_text())
performance_patch = json.loads(performance_state["patch"])
performance_patch["route"].extend([
    {"slot": 2, "source": "wheel", "dest": "filter1.cutoff", "depth": 0.4},
    {"slot": 3, "source": "pressure", "dest": "osc1.pos", "depth": 0.5},
])
performance_state["patch"] = compact_json(performance_patch)


def performance_state_bytes(direct_indexes=()):
    state = json.loads(compact_json(performance_state))
    for index in direct_indexes:
        state["params"][index] = 1.0
    return compact_json(state).encode()


performance_direct_lines = (project_dir / "performance-direct-base.RPP").read_text().splitlines()
midi_performance_lines = (project_dir / "midi-performance-base.RPP").read_text().splitlines()
midi_wheel_lines = (project_dir / "midi-wheel-base.RPP").read_text().splitlines()
midi_pressure_lines = (project_dir / "midi-pressure-base.RPP").read_text().splitlines()
midi_sustain_lines = (project_dir / "midi-sustain-base.RPP").read_text().splitlines()
write_state_project(performance_state_bytes([7, 8, 10]), "performance-direct", performance_direct_lines)
write_state_project(performance_state_bytes(), "midi-performance", midi_performance_lines)
write_state_project(performance_state_bytes([7]), "wheel-direct", performance_direct_lines)
write_state_project(performance_state_bytes(), "midi-wheel", midi_wheel_lines)
write_state_project(performance_state_bytes([8]), "pressure-direct", performance_direct_lines)
write_state_project(performance_state_bytes(), "midi-pressure", midi_pressure_lines)
write_state_project(performance_state_bytes([10]), "sustain-direct", performance_direct_lines)
write_state_project(performance_state_bytes(), "midi-sustain", midi_sustain_lines)


def write_legacy_program_automation_project():
    text = legacy_program_automation_fixture.read_text()
    if '<PARMENV 13:1179058439' not in text:
        raise SystemExit("archived pre-upgrade factory-program lane missing from fixture")
    render_file = (render_dir / "legacy-program-automation.wav").as_posix()
    text = re.sub(r'RENDER_FILE "[^"]*"', f'RENDER_FILE "{render_file}"', text, count=1)
    (project_dir / "legacy-program-automation.RPP").write_text(text)


write_legacy_program_automation_project()
PY

open_save_project legacy-program-savecopy "$PROJECT_DIR/legacy-program-automation.RPP" ''
open_save_project legacy-program-manual-recovery "$PROJECT_DIR/legacy-program-automation.RPP" '0.6299212598425197'
python3 - "$PROJECT_DIR/legacy-program-manual-recovery.RPP" "$RENDER_DIR" <<'PY'
import re
import sys
from pathlib import Path

project = Path(sys.argv[1])
render_file = (Path(sys.argv[2]) / "legacy-program-manual-recovery.wav").as_posix()
text = project.read_text()
text = re.sub(r'RENDER_FILE "[^"]*"', f'RENDER_FILE "{render_file}"', text, count=1)
project.write_text(text)
PY

rm -f "$RENDER_DIR/default.wav" "$RENDER_DIR/altered.wav" "$RENDER_DIR/altered-first.wav" \
  "$RENDER_DIR/exact-state.wav" "$RENDER_DIR/legacy-state.wav" \
  "$RENDER_DIR/host-program.wav" "$RENDER_DIR/host-program-automation.wav" \
  "$RENDER_DIR/legacy-program-automation.wav" \
  "$RENDER_DIR/legacy-program-manual-recovery.wav" \
  "$RENDER_DIR/cutoff-direct.wav" "$RENDER_DIR/cutoff-automation.wav" \
  "$RENDER_DIR/cutoff-automation-first.wav" "$RENDER_DIR/exact-rain-state.wav" \
  "$RENDER_DIR/pitchbend-direct.wav" "$RENDER_DIR/midi-pitchbend.wav" \
  "$RENDER_DIR/pitchbend-min-direct.wav" "$RENDER_DIR/midi-pitchbend-min.wav" \
  "$RENDER_DIR/performance-direct.wav" "$RENDER_DIR/midi-performance.wav" \
  "$RENDER_DIR/wheel-direct.wav" "$RENDER_DIR/midi-wheel.wav" \
  "$RENDER_DIR/pressure-direct.wav" "$RENDER_DIR/midi-pressure.wav" \
  "$RENDER_DIR/sustain-direct.wav" "$RENDER_DIR/midi-sustain.wav" \
  "$RENDER_DIR/allnotes-reference.wav" "$RENDER_DIR/midi-allnotes.wav" \
  "$RENDER_DIR/midi-allsound.wav" \
  "$RENDER_DIR/sample-rate-44100.wav" "$RENDER_DIR/sample-rate-96000.wav" \
  "$RENDER_DIR/sample-rate-88200.wav" "$RENDER_DIR/sample-rate-192000.wav" \
  "$RENDER_DIR/vstpreset-rain.wav" "$RENDER_DIR/vstpreset-flood.wav" \
  "$RENDER_DIR/invalid-malformed-state.wav" "$RENDER_DIR/invalid-future-state.wav" \
  "$RENDER_DIR/invalid-duplicate-key-state.wav" "$RENDER_DIR/invalid-recipe-mismatch-state.wav"
run_reaper default-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/default.RPP"
run_reaper altered-render-1.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/altered.RPP"
cp "$RENDER_DIR/altered.wav" "$RENDER_DIR/altered-first.wav"
run_reaper altered-render-2.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/altered.RPP"
run_reaper host-program-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/host-program.RPP"
run_reaper host-program-automation-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/host-program-automation.RPP"
run_reaper legacy-program-automation-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/legacy-program-automation.RPP"
run_reaper legacy-program-manual-recovery-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/legacy-program-manual-recovery.RPP"
run_reaper cutoff-direct-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/cutoff-direct.RPP"
run_reaper cutoff-automation-render-1.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/cutoff-automation.RPP"
cp "$RENDER_DIR/cutoff-automation.wav" "$RENDER_DIR/cutoff-automation-first.wav"
run_reaper cutoff-automation-render-2.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/cutoff-automation.RPP"
run_reaper pitchbend-direct-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/pitchbend-direct.RPP"
run_reaper midi-pitchbend-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/midi-pitchbend.RPP"
run_reaper pitchbend-min-direct-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/pitchbend-min-direct.RPP"
run_reaper midi-pitchbend-min-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/midi-pitchbend-min.RPP"
run_reaper performance-direct-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/performance-direct.RPP"
run_reaper midi-performance-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/midi-performance.RPP"
run_reaper wheel-direct-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/wheel-direct.RPP"
run_reaper midi-wheel-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/midi-wheel.RPP"
run_reaper pressure-direct-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/pressure-direct.RPP"
run_reaper midi-pressure-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/midi-pressure.RPP"
run_reaper sustain-direct-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/sustain-direct.RPP"
run_reaper midi-sustain-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/midi-sustain.RPP"
run_reaper allnotes-reference-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/allnotes-reference.RPP"
run_reaper midi-allnotes-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/midi-allnotes.RPP"
run_reaper midi-allsound-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/midi-allsound.RPP"
run_reaper sample-rate-44100-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/sample-rate-44100.RPP"
run_reaper sample-rate-96000-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/sample-rate-96000.RPP"
run_reaper sample-rate-88200-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/sample-rate-88200.RPP"
run_reaper sample-rate-192000-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/sample-rate-192000.RPP"
run_reaper vstpreset-rain-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/vstpreset-rain.RPP"
run_reaper vstpreset-flood-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/vstpreset-flood.RPP"
run_reaper exact-rain-state-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/exact-rain-state.RPP"
run_reaper exact-state-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/exact-state.RPP"
run_reaper legacy-state-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/legacy-state.RPP"
run_reaper invalid-malformed-state-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/invalid-malformed-state.RPP"
run_reaper invalid-future-state-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/invalid-future-state.RPP"
run_reaper invalid-duplicate-key-state-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/invalid-duplicate-key-state.RPP"
run_reaper invalid-recipe-mismatch-state-render.stdout.log "$REAPER_BIN" -nosplash -ignoreerrors -renderproject "$PROJECT_DIR/invalid-recipe-mismatch-state.RPP"

scale_probe 1x '1.0'
scale_probe 125x '1.25'

A11_REPORT=$RUNDIR/reaper-a11-osc1.json
rm -f "$A11_REPORT"
timeout 120 xvfb-run -a -s '-screen 0 1600x1000x24'   python3 "$SCRIPT_DIR/reaper-a11-osc1.py"     --reaper "$REAPER_INPUT_ABS"     --bundle "$BUNDLE_INPUT"     --output "$A11_REPORT"   >"$LOG_DIR/a11-osc1.stdout.log" 2>&1
[ -f "$A11_REPORT" ]
grep -q '"status": "passed"' "$A11_REPORT"

python3 - "$RUNDIR" "$LEGACY_PROGRAM_AUTOMATION_FIXTURE" \
  "$SCRIPT_DIR/../fixtures/preset-exchange/rain-chain-linux.vstpreset" \
  "$SCRIPT_DIR/../fixtures/portable-state/states/presets/exact/080-rain-chain.json" \
  "$SCRIPT_DIR/../fixtures/preset-exchange/flood-lock-legacy-linux.vstpreset" \
  "$SCRIPT_DIR/../fixtures/portable-state/states/presets/exact/001-flood-lock.json" \
  "$SCRIPT_DIR/../fixtures/portable-state/states/presets/legacy/001-flood-lock.json" <<'PY'
import base64
import hashlib
import json
import math
import re
import sys
import wave
from pathlib import Path

outdir = Path(sys.argv[1])
legacy_fixture_path = Path(sys.argv[2])
vstpreset_fixture_path = Path(sys.argv[3])
rain_exact_fixture_path = Path(sys.argv[4])
flood_vstpreset_fixture_path = Path(sys.argv[5])
flood_exact_fixture_path = Path(sys.argv[6])
flood_legacy_fixture_path = Path(sys.argv[7])
a11_report = json.loads((outdir / 'reaper-a11-osc1.json').read_text())
render = outdir / 'render'
projects = outdir / 'projects'
logs = outdir / 'logs'


def scale_geometry(label):
    geometry = {}
    for line in (logs / f'scale-{label}.geometry').read_text().splitlines():
        key, _, value = line.partition('=')
        geometry[key] = value
    lua_log = (logs / f'scale-{label}-open-editor.lua.log').read_text()
    child = None
    tree_path = logs / f'scale-{label}.geometry.tree'
    if tree_path.exists():
        for line in tree_path.read_text().splitlines():
            match = re.match(r'^(\s*)0x[0-9a-fA-F]+\s+.*?(\d+)x(\d+)\+', line)
            if not match:
                continue
            indent = len(match.group(1))
            width = int(match.group(2))
            height = int(match.group(3))
            if width <= 1 or height <= 1:
                continue
            candidate = (indent, width * height, width, height)
            if child is None or candidate[:2] > child[:2]:
                child = candidate
    return {
        'editor_open_ready': 'ready ' in lua_log and 'open=true' in lua_log,
        'window_name': geometry.get('name'),
        'width': int(geometry['width']),
        'height': int(geometry['height']),
        'plugin_child_width': child[2] if child else None,
        'plugin_child_height': child[3] if child else None,
    }


scale_1x = scale_geometry('1x')
scale_125x = scale_geometry('125x')
scale_width_ratio = scale_125x['plugin_child_width'] / scale_1x['plugin_child_width']


def pcm(path):
    with wave.open(str(path), 'rb') as wav:
        params = wav.getparams()
        data = wav.readframes(wav.getnframes())
    return params, data


def pcm24_stats(data):
    peak = 0
    nonzero = 0
    total = 0
    for i in range(0, len(data), 3):
        value = data[i] | (data[i + 1] << 8) | (data[i + 2] << 16)
        if value & 0x800000:
            value -= 1 << 24
        total += 1
        nonzero += bool(value)
        peak = max(peak, abs(value))
    return {
        'peak24': peak,
        'peak_fs': peak / float(1 << 23),
        'peak_dbfs': 20.0 * math.log10(max(peak, 1) / float(1 << 23)),
        'nonzero_fraction': nonzero / total if total else 0.0,
    }


def pcm_frame_slice(data, start_frame, end_frame):
    return data[start_frame * 6:end_frame * 6]


def state_summary(path):
    with open(path, newline='') as handle:
        lines = handle.read().splitlines()
    in_vst = False
    chunks = []
    for line in lines:
        if '<VST "VST3i: Forge' in line:
            in_vst = True
            continue
        if in_vst:
            token = line.strip()
            if line.startswith('        ') and re.fullmatch(r'[A-Za-z0-9+/=]+', token):
                chunks.append(token)
            elif chunks:
                break
    raw = b''.join(base64.b64decode(chunk) for chunk in chunks)
    text = raw.decode('utf-8', 'ignore')
    params_match = re.search(r'"params"\s*:\s*\[([^\]]*)\]', text)
    params = []
    if params_match:
        params = [float(value) for value in params_match.group(1).split(',')]
    return {
        'state_byte_len': len(raw),
        'state_sha256': hashlib.sha256(raw).hexdigest(),
        'first_param': params[0] if params else None,
        'stable_scalar_values': params[:7],
        'performance_values': params[7:10] if len(params) > 9 else [],
        'all_param_values': params,
        'program_value': params[13] if len(params) > 13 else None,
        'contains_recipe_identity': '"recipes"' in text and '"name":"Basic"' in text and '"revision":1' in text,
    }


def parameter_envelope_summary(path, parameter, expected_value):
    with open(path, newline='') as handle:
        lines = handle.read().splitlines()
    found = False
    points = []
    in_envelope = False
    marker = f'<PARMENV {parameter}:'
    for line in lines:
        stripped = line.strip()
        if marker in line:
            found = True
            in_envelope = True
            continue
        if in_envelope:
            if stripped.startswith('PT '):
                fields = stripped.split()
                if len(fields) >= 3:
                    points.append({'time': float(fields[1]), 'value': float(fields[2])})
            elif stripped == '>':
                break
    initial_values = [point['value'] for point in points if point['time'] <= 0.0]
    return {
        'present': found,
        'point_count': len(points),
        'points': points,
        'initial_values': initial_values,
        'initial_matches_expected': bool(initial_values) and all(
            abs(value - expected_value) < 0.00001 for value in initial_values
        ),
    }


def program_envelope_summary(path):
    result = parameter_envelope_summary(path, 13, 0.6299212598425197)
    result['initial_selects_rain_chain'] = result.pop('initial_matches_expected')
    return result

try:
    default_params, default_pcm = pcm(render / 'default.wav')
    altered_params, altered_pcm = pcm(render / 'altered.wav')
    repeat_params, repeat_pcm = pcm(render / 'altered-first.wav')
    host_program_params, host_program_pcm = pcm(render / 'host-program.wav')
    automation_params, automation_pcm = pcm(render / 'host-program-automation.wav')
    legacy_automation_params, legacy_automation_pcm = pcm(render / 'legacy-program-automation.wav')
    manual_recovery_params, manual_recovery_pcm = pcm(render / 'legacy-program-manual-recovery.wav')
    cutoff_direct_params, cutoff_direct_pcm = pcm(render / 'cutoff-direct.wav')
    cutoff_automation_params, cutoff_automation_pcm = pcm(render / 'cutoff-automation.wav')
    cutoff_repeat_params, cutoff_repeat_pcm = pcm(render / 'cutoff-automation-first.wav')
    pitchbend_direct_params, pitchbend_direct_pcm = pcm(render / 'pitchbend-direct.wav')
    midi_pitchbend_params, midi_pitchbend_pcm = pcm(render / 'midi-pitchbend.wav')
    pitchbend_min_direct_params, pitchbend_min_direct_pcm = pcm(render / 'pitchbend-min-direct.wav')
    midi_pitchbend_min_params, midi_pitchbend_min_pcm = pcm(render / 'midi-pitchbend-min.wav')
    performance_direct_params, performance_direct_pcm = pcm(render / 'performance-direct.wav')
    midi_performance_params, midi_performance_pcm = pcm(render / 'midi-performance.wav')
    wheel_direct_params, wheel_direct_pcm = pcm(render / 'wheel-direct.wav')
    midi_wheel_params, midi_wheel_pcm = pcm(render / 'midi-wheel.wav')
    pressure_direct_params, pressure_direct_pcm = pcm(render / 'pressure-direct.wav')
    midi_pressure_params, midi_pressure_pcm = pcm(render / 'midi-pressure.wav')
    sustain_direct_params, sustain_direct_pcm = pcm(render / 'sustain-direct.wav')
    midi_sustain_params, midi_sustain_pcm = pcm(render / 'midi-sustain.wav')
    allnotes_reference_params, allnotes_reference_pcm = pcm(render / 'allnotes-reference.wav')
    midi_allnotes_params, midi_allnotes_pcm = pcm(render / 'midi-allnotes.wav')
    midi_allsound_params, midi_allsound_pcm = pcm(render / 'midi-allsound.wav')
    sample_rate_44100_params, sample_rate_44100_pcm = pcm(render / 'sample-rate-44100.wav')
    sample_rate_96000_params, sample_rate_96000_pcm = pcm(render / 'sample-rate-96000.wav')
    sample_rate_88200_params, sample_rate_88200_pcm = pcm(render / 'sample-rate-88200.wav')
    sample_rate_192000_params, sample_rate_192000_pcm = pcm(render / 'sample-rate-192000.wav')
    vstpreset_params, vstpreset_pcm = pcm(render / 'vstpreset-rain.wav')
    flood_vstpreset_params, flood_vstpreset_pcm = pcm(render / 'vstpreset-flood.wav')
    exact_rain_params, exact_rain_pcm = pcm(render / 'exact-rain-state.wav')
    exact_params, exact_pcm = pcm(render / 'exact-state.wav')
    legacy_params, legacy_pcm = pcm(render / 'legacy-state.wav')
    invalid_malformed_params, invalid_malformed_pcm = pcm(render / 'invalid-malformed-state.wav')
    invalid_future_params, invalid_future_pcm = pcm(render / 'invalid-future-state.wav')
    invalid_duplicate_params, invalid_duplicate_pcm = pcm(render / 'invalid-duplicate-key-state.wav')
    invalid_recipe_params, invalid_recipe_pcm = pcm(render / 'invalid-recipe-mismatch-state.wav')
except Exception as exc:
    print(f'missing or invalid render output: {exc}', file=sys.stderr)
    sys.exit(1)

expected = (2, 3, 48000, 144000)
actual = tuple(default_params[:4])
if (
    actual != expected
    or tuple(altered_params[:4]) != expected
    or tuple(repeat_params[:4]) != expected
    or tuple(host_program_params[:4]) != expected
    or tuple(automation_params[:4]) != expected
    or tuple(legacy_automation_params[:4]) != expected
    or tuple(manual_recovery_params[:4]) != expected
    or tuple(cutoff_direct_params[:4]) != expected
    or tuple(cutoff_automation_params[:4]) != expected
    or tuple(cutoff_repeat_params[:4]) != expected
    or tuple(pitchbend_direct_params[:4]) != expected
    or tuple(midi_pitchbend_params[:4]) != expected
    or tuple(pitchbend_min_direct_params[:4]) != expected
    or tuple(midi_pitchbend_min_params[:4]) != expected
    or tuple(performance_direct_params[:4]) != expected
    or tuple(midi_performance_params[:4]) != expected
    or tuple(wheel_direct_params[:4]) != expected
    or tuple(midi_wheel_params[:4]) != expected
    or tuple(pressure_direct_params[:4]) != expected
    or tuple(midi_pressure_params[:4]) != expected
    or tuple(sustain_direct_params[:4]) != expected
    or tuple(midi_sustain_params[:4]) != expected
    or tuple(allnotes_reference_params[:4]) != expected
    or tuple(midi_allnotes_params[:4]) != expected
    or tuple(midi_allsound_params[:4]) != expected
    or tuple(sample_rate_44100_params[:4]) != (2, 3, 44100, 132300)
    or tuple(sample_rate_96000_params[:4]) != (2, 3, 96000, 288000)
    or tuple(sample_rate_88200_params[:4]) != (2, 3, 88200, 264600)
    or tuple(sample_rate_192000_params[:4]) != (2, 3, 192000, 576000)
    or tuple(vstpreset_params[:4]) != expected
    or tuple(flood_vstpreset_params[:4]) != expected
    or tuple(exact_rain_params[:4]) != expected
    or tuple(exact_params[:4]) != expected
    or tuple(legacy_params[:4]) != expected
    or tuple(invalid_malformed_params[:4]) != expected
    or tuple(invalid_future_params[:4]) != expected
    or tuple(invalid_duplicate_params[:4]) != expected
    or tuple(invalid_recipe_params[:4]) != expected
):
    print(f'unexpected WAV shape: {actual}, expected {expected}', file=sys.stderr)
    sys.exit(1)

def_state = state_summary(projects / 'default.RPP')
alt_state = state_summary(projects / 'altered.RPP')
host_program_state = state_summary(projects / 'host-program.RPP')
automation_state = state_summary(projects / 'host-program-automation.RPP')
automation_envelope = program_envelope_summary(projects / 'host-program-automation.RPP')
legacy_automation_state = state_summary(projects / 'legacy-program-automation.RPP')
legacy_automation_envelope = program_envelope_summary(projects / 'legacy-program-automation.RPP')
manual_recovery_state = state_summary(projects / 'legacy-program-manual-recovery.RPP')
manual_recovery_envelope = program_envelope_summary(projects / 'legacy-program-manual-recovery.RPP')
savecopy_envelope = program_envelope_summary(projects / 'legacy-program-savecopy.RPP')
fixture_envelope = program_envelope_summary(legacy_fixture_path)
fixture_bytes = legacy_fixture_path.read_bytes()
fixture_sha256 = hashlib.sha256(fixture_bytes).hexdigest()
vstpreset_fixture_bytes = vstpreset_fixture_path.read_bytes()
vstpreset_fixture_sha256 = hashlib.sha256(vstpreset_fixture_bytes).hexdigest()
rain_state_fixture_bytes = rain_exact_fixture_path.read_bytes()
rain_state_fixture_sha256 = hashlib.sha256(rain_state_fixture_bytes).hexdigest()
vstpreset_embeds_rain_state = rain_state_fixture_bytes in vstpreset_fixture_bytes
vstpreset_build_log = (logs / 'vstpreset-rain-build.lua.log').read_text()
vstpreset_build_evidence = [
    line for line in vstpreset_build_log.splitlines()
    if line.startswith(('setvstpreset', 'getvstpreset', 'vstpresetparam'))
]
flood_vstpreset_fixture_bytes = flood_vstpreset_fixture_path.read_bytes()
flood_vstpreset_fixture_sha256 = hashlib.sha256(flood_vstpreset_fixture_bytes).hexdigest()
flood_exact_fixture_bytes = flood_exact_fixture_path.read_bytes()
flood_exact_fixture_sha256 = hashlib.sha256(flood_exact_fixture_bytes).hexdigest()
flood_legacy_fixture_bytes = flood_legacy_fixture_path.read_bytes()
flood_legacy_fixture_sha256 = hashlib.sha256(flood_legacy_fixture_bytes).hexdigest()
flood_vstpreset_embeds_legacy_state = flood_legacy_fixture_bytes in flood_vstpreset_fixture_bytes
flood_vstpreset_build_log = (logs / 'vstpreset-flood-build.lua.log').read_text()
flood_vstpreset_build_evidence = [
    line for line in flood_vstpreset_build_log.splitlines()
    if line.startswith(('setvstpreset', 'getvstpreset', 'vstpresetparam'))
]
savecopy_log = (logs / 'legacy-program-savecopy-open-save.lua.log').read_text()
manual_recovery_log = (logs / 'legacy-program-manual-recovery-open-save.lua.log').read_text()
cutoff_direct_state = state_summary(projects / 'cutoff-direct.RPP')
pitchbend_direct_state = state_summary(projects / 'pitchbend-direct.RPP')
pitchbend_min_direct_state = state_summary(projects / 'pitchbend-min-direct.RPP')
performance_direct_state = state_summary(projects / 'performance-direct.RPP')
wheel_direct_state = state_summary(projects / 'wheel-direct.RPP')
pressure_direct_state = state_summary(projects / 'pressure-direct.RPP')
sustain_direct_state = state_summary(projects / 'sustain-direct.RPP')
midi_pitchbend_project_text = (projects / 'midi-pitchbend.RPP').read_text()
midi_pitchbend_min_project_text = (projects / 'midi-pitchbend-min.RPP').read_text()
midi_performance_project_text = (projects / 'midi-performance.RPP').read_text()
midi_wheel_project_text = (projects / 'midi-wheel.RPP').read_text()
midi_pressure_project_text = (projects / 'midi-pressure.RPP').read_text()
midi_sustain_project_text = (projects / 'midi-sustain.RPP').read_text()
midi_allnotes_project_text = (projects / 'midi-allnotes.RPP').read_text()
midi_allsound_project_text = (projects / 'midi-allsound.RPP').read_text()
expected_scalars = [0.9, 0.75, 0.62, 0.58, 0.77, 0.66, 0.44]
cutoff_automation_envelopes = [
    parameter_envelope_summary(projects / 'cutoff-automation.RPP', parameter, expected)
    for parameter, expected in enumerate(expected_scalars)
]
cutoff_automation_envelope = cutoff_automation_envelopes[0]
vstpreset_state = state_summary(projects / 'vstpreset-rain.RPP')
flood_vstpreset_state = state_summary(projects / 'vstpreset-flood.RPP')
exact_rain_state = state_summary(projects / 'exact-rain-state.RPP')
exact_state = state_summary(projects / 'exact-state.RPP')
legacy_state = state_summary(projects / 'legacy-state.RPP')
diff_count = sum(a != b for a, b in zip(altered_pcm, repeat_pcm))
changed_pcm_bytes = sum(a != b for a, b in zip(default_pcm, altered_pcm))
exact_legacy_diff_count = sum(a != b for a, b in zip(exact_pcm, legacy_pcm))
exact_default_changed = sum(a != b for a, b in zip(exact_pcm, default_pcm))
invalid_state_pcm_map = {
    'malformed': invalid_malformed_pcm,
    'future_version': invalid_future_pcm,
    'duplicate_key': invalid_duplicate_pcm,
    'recipe_mismatch': invalid_recipe_pcm,
}
invalid_state_diffs = {
    name: {
        'default': sum(a != b for a, b in zip(data, default_pcm)),
        'exact_fixture': sum(a != b for a, b in zip(data, exact_pcm)),
    }
    for name, data in invalid_state_pcm_map.items()
}
vstpreset_exact_rain_diff_count = sum(a != b for a, b in zip(vstpreset_pcm, exact_rain_pcm))
vstpreset_default_diff_count = sum(a != b for a, b in zip(vstpreset_pcm, default_pcm))
flood_vstpreset_exact_diff_count = sum(a != b for a, b in zip(flood_vstpreset_pcm, exact_pcm))
flood_vstpreset_legacy_diff_count = sum(a != b for a, b in zip(flood_vstpreset_pcm, legacy_pcm))
flood_vstpreset_default_diff_count = sum(a != b for a, b in zip(flood_vstpreset_pcm, default_pcm))
host_exact_rain_diff_count = sum(a != b for a, b in zip(host_program_pcm, exact_rain_pcm))
host_default_changed = sum(a != b for a, b in zip(host_program_pcm, default_pcm))
automation_exact_rain_diff_count = sum(a != b for a, b in zip(automation_pcm, exact_rain_pcm))
automation_default_diff_count = sum(a != b for a, b in zip(automation_pcm, default_pcm))
legacy_automation_default_diff_count = sum(a != b for a, b in zip(legacy_automation_pcm, default_pcm))
legacy_automation_unautomated_diff_count = sum(a != b for a, b in zip(legacy_automation_pcm, automation_pcm))
legacy_automation_exact_rain_diff_count = sum(a != b for a, b in zip(legacy_automation_pcm, exact_rain_pcm))
manual_recovery_exact_rain_diff_count = sum(a != b for a, b in zip(manual_recovery_pcm, exact_rain_pcm))
manual_recovery_default_diff_count = sum(a != b for a, b in zip(manual_recovery_pcm, default_pcm))
cutoff_automation_direct_diff_count = sum(
    a != b for a, b in zip(cutoff_automation_pcm, cutoff_direct_pcm)
)
cutoff_automation_default_diff_count = sum(a != b for a, b in zip(cutoff_automation_pcm, default_pcm))
cutoff_automation_repeat_diff_count = sum(a != b for a, b in zip(cutoff_automation_pcm, cutoff_repeat_pcm))
pitchbend_direct_diff_count = sum(a != b for a, b in zip(midi_pitchbend_pcm, pitchbend_direct_pcm))
pitchbend_default_diff_count = sum(a != b for a, b in zip(midi_pitchbend_pcm, default_pcm))
pitchbend_min_direct_diff_count = sum(a != b for a, b in zip(midi_pitchbend_min_pcm, pitchbend_min_direct_pcm))
pitchbend_min_default_diff_count = sum(a != b for a, b in zip(midi_pitchbend_min_pcm, default_pcm))
performance_direct_diff_count = sum(a != b for a, b in zip(midi_performance_pcm, performance_direct_pcm))
performance_default_diff_count = sum(a != b for a, b in zip(midi_performance_pcm, default_pcm))
wheel_direct_diff_count = sum(a != b for a, b in zip(midi_wheel_pcm, wheel_direct_pcm))
wheel_default_diff_count = sum(a != b for a, b in zip(midi_wheel_pcm, default_pcm))
pressure_direct_diff_count = sum(a != b for a, b in zip(midi_pressure_pcm, pressure_direct_pcm))
pressure_default_diff_count = sum(a != b for a, b in zip(midi_pressure_pcm, default_pcm))
sustain_direct_diff_count = sum(a != b for a, b in zip(midi_sustain_pcm, sustain_direct_pcm))
sustain_default_diff_count = sum(a != b for a, b in zip(midi_sustain_pcm, default_pcm))
allnotes_reference_diff_count = sum(a != b for a, b in zip(midi_allnotes_pcm, allnotes_reference_pcm))
allnotes_default_diff_count = sum(a != b for a, b in zip(midi_allnotes_pcm, default_pcm))
allsound_prefix_diff_count = sum(
    a != b
    for a, b in zip(
        pcm_frame_slice(midi_allsound_pcm, 0, 71520),
        pcm_frame_slice(default_pcm, 0, 71520),
    )
)
allsound_default_diff_count = sum(a != b for a, b in zip(midi_allsound_pcm, default_pcm))
allsound_pretrigger_stats = pcm24_stats(pcm_frame_slice(midi_allsound_pcm, 60000, 71520))
allsound_tail_stats = pcm24_stats(pcm_frame_slice(midi_allsound_pcm, 76800, 144000))
recalled_scalars = alt_state['stable_scalar_values']
stable_scalar_recall = len(recalled_scalars) == len(expected_scalars) and all(
    abs(actual - expected) < 0.000001
    for actual, expected in zip(recalled_scalars, expected_scalars)
)
expected_fixture_scalars = [0.43, 0.5663233347786729, 0.42, 0.0, 0.45, 0.0, 0.0]
expected_rain_scalars = [0.84, 0.5663233347786729, 0.32, 0.0, 0.45, 0.0, 0.0]
expected_rain_program = 0.6299212598425197


def scalars_match(state, expected):
    values = state['stable_scalar_values']
    return len(values) == len(expected) and all(
        abs(actual - wanted) < 0.000001
        for actual, wanted in zip(values, expected)
    )


def fixture_scalars_match(state):
    return scalars_match(state, expected_fixture_scalars)


def rain_scalars_match(state):
    return scalars_match(state, expected_rain_scalars)


def rain_program_match(state):
    value = state['program_value']
    return value is not None and abs(value - expected_rain_program) < 0.000001


checks = {
    'default_nonzero': pcm24_stats(default_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(default_pcm)['peak_fs'] > 0.001,
    'altered_nonzero': pcm24_stats(altered_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(altered_pcm)['peak_fs'] > 0.001,
    'exact_state_nonzero': pcm24_stats(exact_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(exact_pcm)['peak_fs'] > 0.001,
    'legacy_state_nonzero': pcm24_stats(legacy_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(legacy_pcm)['peak_fs'] > 0.001,
    'host_program_nonzero': pcm24_stats(host_program_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(host_program_pcm)['peak_fs'] > 0.001,
    'exact_rain_state_nonzero': pcm24_stats(exact_rain_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(exact_rain_pcm)['peak_fs'] > 0.001,
    'vstpreset_nonzero': pcm24_stats(vstpreset_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(vstpreset_pcm)['peak_fs'] > 0.001,
    'program_automation_nonzero': pcm24_stats(automation_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(automation_pcm)['peak_fs'] > 0.001,
    'legacy_program_automation_nonzero': pcm24_stats(legacy_automation_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(legacy_automation_pcm)['peak_fs'] > 0.001,
    'legacy_program_manual_recovery_nonzero': pcm24_stats(manual_recovery_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(manual_recovery_pcm)['peak_fs'] > 0.001,
    'cutoff_direct_nonzero': pcm24_stats(cutoff_direct_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(cutoff_direct_pcm)['peak_fs'] > 0.001,
    'cutoff_automation_nonzero': pcm24_stats(cutoff_automation_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(cutoff_automation_pcm)['peak_fs'] > 0.001,
    'pitchbend_direct_nonzero': pcm24_stats(pitchbend_direct_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(pitchbend_direct_pcm)['peak_fs'] > 0.001,
    'midi_pitchbend_nonzero': pcm24_stats(midi_pitchbend_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(midi_pitchbend_pcm)['peak_fs'] > 0.001,
    'pitchbend_min_direct_nonzero': pcm24_stats(pitchbend_min_direct_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(pitchbend_min_direct_pcm)['peak_fs'] > 0.001,
    'midi_pitchbend_min_nonzero': pcm24_stats(midi_pitchbend_min_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(midi_pitchbend_min_pcm)['peak_fs'] > 0.001,
    'performance_direct_nonzero': pcm24_stats(performance_direct_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(performance_direct_pcm)['peak_fs'] > 0.001,
    'midi_performance_nonzero': pcm24_stats(midi_performance_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(midi_performance_pcm)['peak_fs'] > 0.001,
    'wheel_direct_nonzero': pcm24_stats(wheel_direct_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(wheel_direct_pcm)['peak_fs'] > 0.001,
    'midi_wheel_nonzero': pcm24_stats(midi_wheel_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(midi_wheel_pcm)['peak_fs'] > 0.001,
    'pressure_direct_nonzero': pcm24_stats(pressure_direct_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(pressure_direct_pcm)['peak_fs'] > 0.001,
    'midi_pressure_nonzero': pcm24_stats(midi_pressure_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(midi_pressure_pcm)['peak_fs'] > 0.001,
    'sustain_direct_nonzero': pcm24_stats(sustain_direct_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(sustain_direct_pcm)['peak_fs'] > 0.001,
    'midi_sustain_nonzero': pcm24_stats(midi_sustain_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(midi_sustain_pcm)['peak_fs'] > 0.001,
    'allnotes_reference_nonzero': pcm24_stats(allnotes_reference_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(allnotes_reference_pcm)['peak_fs'] > 0.001,
    'midi_allnotes_nonzero': pcm24_stats(midi_allnotes_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(midi_allnotes_pcm)['peak_fs'] > 0.001,
    'midi_allsound_pretrigger_nonzero': allsound_pretrigger_stats['nonzero_fraction'] > 0.05 and allsound_pretrigger_stats['peak_fs'] > 0.001,
    'repeat_pcm_identical': altered_pcm == repeat_pcm and diff_count == 0,
    'restored_states_differ_in_render': default_pcm != altered_pcm and changed_pcm_bytes > 1000,
    'exact_legacy_pcm_identical': exact_pcm == legacy_pcm and exact_legacy_diff_count == 0,
    'legacy_restore_differs_from_default': exact_pcm != default_pcm and exact_default_changed > 1000,
    'invalid_malformed_state_rejected_without_partial_restore': invalid_malformed_pcm == default_pcm and invalid_state_diffs['malformed']['default'] == 0 and invalid_state_diffs['malformed']['exact_fixture'] > 1000,
    'invalid_future_state_rejected_without_partial_restore': invalid_future_pcm == default_pcm and invalid_state_diffs['future_version']['default'] == 0 and invalid_state_diffs['future_version']['exact_fixture'] > 1000,
    'invalid_duplicate_key_state_rejected_without_partial_restore': invalid_duplicate_pcm == default_pcm and invalid_state_diffs['duplicate_key']['default'] == 0 and invalid_state_diffs['duplicate_key']['exact_fixture'] > 1000,
    'invalid_recipe_mismatch_state_rejected_without_partial_restore': invalid_recipe_pcm == default_pcm and invalid_state_diffs['recipe_mismatch']['default'] == 0 and invalid_state_diffs['recipe_mismatch']['exact_fixture'] > 1000,
    'host_program_matches_exact_rain_render': host_program_pcm == exact_rain_pcm and host_exact_rain_diff_count == 0,
    'host_program_differs_from_default': host_program_pcm != default_pcm and host_default_changed > 1000,
    'vstpreset_fixture_exact': len(vstpreset_fixture_bytes) == 1624 and vstpreset_fixture_sha256 == 'fb28b79ff4cf0a0096cceb693f9ec3f9994d1e830d59132441d6ce5bd0dea37e',
    'vstpreset_embeds_exact_rain_state': len(rain_state_fixture_bytes) == 764 and rain_state_fixture_sha256 == 'c938c498ea7474c5873282f954a8f5af560963db787102da117b610771330ab7' and vstpreset_embeds_rain_state,
    'vstpreset_host_api_load_reported': 'setvstpreset=true' in vstpreset_build_log and 'getvstpreset=true' in vstpreset_build_log,
    'vstpreset_host_returned_state': rain_program_match(vstpreset_state) and rain_scalars_match(vstpreset_state),
    'vstpreset_matches_exact_rain_render': vstpreset_pcm == exact_rain_pcm and vstpreset_exact_rain_diff_count == 0,
    'vstpreset_differs_from_default': vstpreset_pcm != default_pcm and vstpreset_default_diff_count > 1000,
    'flood_vstpreset_nonzero': pcm24_stats(flood_vstpreset_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(flood_vstpreset_pcm)['peak_fs'] > 0.001,
    'flood_vstpreset_fixture_exact': len(flood_vstpreset_fixture_bytes) == 1238 and flood_vstpreset_fixture_sha256 == '906d0c973c0ee0d8e75c546cb91e0b7180562d1fcf002e4efc982a7457d3246a',
    'flood_vstpreset_embeds_legacy_state': len(flood_legacy_fixture_bytes) == 571 and flood_legacy_fixture_sha256 == '698675b6b0dc49906c73cbba6b1fe7609e8e1f7902218a47593c409a61aef799' and flood_vstpreset_embeds_legacy_state,
    'flood_vstpreset_exact_state_fixture_exact': len(flood_exact_fixture_bytes) == 702 and flood_exact_fixture_sha256 == 'ea97ff6cfa08c07de369ec7490b102aca6ea164eeb40d0703d9c388f69f9fab0',
    'flood_vstpreset_host_api_load_reported': 'setvstpreset=true' in flood_vstpreset_build_log and 'getvstpreset=true' in flood_vstpreset_build_log,
    'flood_vstpreset_host_returned_state': fixture_scalars_match(flood_vstpreset_state),
    'flood_vstpreset_matches_exact_state_render': flood_vstpreset_pcm == exact_pcm and flood_vstpreset_exact_diff_count == 0,
    'flood_vstpreset_matches_legacy_state_render': flood_vstpreset_pcm == legacy_pcm and flood_vstpreset_legacy_diff_count == 0,
    'flood_vstpreset_differs_from_default': flood_vstpreset_pcm != default_pcm and flood_vstpreset_default_diff_count > 1000,
    'program_automation_not_exposed': not automation_envelope['present'],
    'program_automation_render_matches_unautomated_default': automation_pcm == default_pcm and automation_default_diff_count == 0,
    'program_automation_not_applied_as_exact_rain': automation_pcm != exact_rain_pcm and automation_exact_rain_diff_count > 1000,
    'legacy_program_automation_fixture_preserved': fixture_sha256 == '11cfa2c59c4f66b7d71adc97f399e9d9b801e485488bc4473dda492a829c5da6' and fixture_envelope['present'] and fixture_envelope['initial_selects_rain_chain'],
    'legacy_program_automation_project_fixture_present': legacy_automation_envelope['present'] and legacy_automation_envelope['initial_selects_rain_chain'],
    'legacy_program_automation_reopen_lane_unavailable': 'programenvelope=false' in savecopy_log,
    'legacy_program_automation_savecopy_lane_lost': not savecopy_envelope['present'],
    'legacy_program_automation_ignored_in_offline_render': legacy_automation_pcm == automation_pcm and legacy_automation_unautomated_diff_count == 0,
    'legacy_program_automation_not_applied_as_exact_rain': legacy_automation_pcm != exact_rain_pcm and legacy_automation_exact_rain_diff_count > 1000,
    'legacy_program_manual_recovery_direct_selection': 'setparam13=true' in manual_recovery_log and 'recoveredparam13 value=0.629921' in manual_recovery_log,
    'legacy_program_manual_recovery_state': rain_program_match(manual_recovery_state) and rain_scalars_match(manual_recovery_state),
    'legacy_program_manual_recovery_lane_not_resurrected': not manual_recovery_envelope['present'],
    'legacy_program_manual_recovery_matches_exact_rain_render': manual_recovery_pcm == exact_rain_pcm and manual_recovery_exact_rain_diff_count == 0,
    'legacy_program_manual_recovery_differs_from_default': manual_recovery_pcm != default_pcm and manual_recovery_default_diff_count > 1000,
    'scalar_automation_matches_direct_render': cutoff_automation_pcm == cutoff_direct_pcm and cutoff_automation_direct_diff_count == 0,
    'scalar_automation_differs_from_default': cutoff_automation_pcm != default_pcm and cutoff_automation_default_diff_count > 1000,
    'scalar_automation_envelope_persisted': cutoff_automation_envelope['present'] and cutoff_automation_envelope['initial_matches_expected'],
    'scalar_automation_all_envelopes_persisted': all(
        envelope['present'] and envelope['initial_matches_expected']
        for envelope in cutoff_automation_envelopes
    ),
    'scalar_automation_repeat_pcm_identical': cutoff_automation_pcm == cutoff_repeat_pcm and cutoff_automation_repeat_diff_count == 0,
    'midi_pitchbend_event_recorded': '\n        E 0 e0 7f 7f' in midi_pitchbend_project_text,
    'midi_pitchbend_matches_direct_render': midi_pitchbend_pcm == pitchbend_direct_pcm and pitchbend_direct_diff_count == 0,
    'midi_pitchbend_differs_from_center_default': midi_pitchbend_pcm != default_pcm and pitchbend_default_diff_count > 1000,
    'midi_pitchbend_min_event_recorded': '\n        E 0 e0 00 00' in midi_pitchbend_min_project_text,
    'midi_pitchbend_min_matches_direct_render': midi_pitchbend_min_pcm == pitchbend_min_direct_pcm and pitchbend_min_direct_diff_count == 0,
    'midi_pitchbend_min_differs_from_center_default': midi_pitchbend_min_pcm != default_pcm and pitchbend_min_default_diff_count > 1000,
    'midi_performance_events_recorded': all(
        event in midi_performance_project_text
        for event in ['\n        E 0 b0 01 7f', '\n        E 0 d0 7f 00', '\n        E 0 b0 40 7f']
    ),
    'midi_performance_matches_direct_render': midi_performance_pcm == performance_direct_pcm and performance_direct_diff_count == 0,
    'midi_performance_differs_from_center_default': midi_performance_pcm != default_pcm and performance_default_diff_count > 1000,
    'midi_wheel_event_recorded': '\n        E 0 b0 01 7f' in midi_wheel_project_text and '\n        E 0 d0 7f 00' not in midi_wheel_project_text and '\n        E 0 b0 40 7f' not in midi_wheel_project_text,
    'midi_pressure_event_recorded': '\n        E 0 d0 7f 00' in midi_pressure_project_text and '\n        E 0 b0 01 7f' not in midi_pressure_project_text and '\n        E 0 b0 40 7f' not in midi_pressure_project_text,
    'midi_sustain_event_recorded': '\n        E 0 b0 40 7f' in midi_sustain_project_text and '\n        E 0 b0 01 7f' not in midi_sustain_project_text and '\n        E 0 d0 7f 00' not in midi_sustain_project_text,
    'midi_wheel_matches_direct_render': midi_wheel_pcm == wheel_direct_pcm and wheel_direct_diff_count == 0,
    'midi_wheel_differs_from_center_default': midi_wheel_pcm != default_pcm and wheel_default_diff_count > 1000,
    'midi_pressure_matches_direct_render': midi_pressure_pcm == pressure_direct_pcm and pressure_direct_diff_count == 0,
    'midi_pressure_differs_from_center_default': midi_pressure_pcm != default_pcm and pressure_default_diff_count > 1000,
    'midi_sustain_matches_direct_render': midi_sustain_pcm == sustain_direct_pcm and sustain_direct_diff_count == 0,
    'midi_sustain_differs_from_center_default': midi_sustain_pcm != default_pcm and sustain_default_diff_count > 1000,
    'midi_allnotes_event_recorded': midi_allnotes_project_text.count('\n        E 960 b0 7b 00') >= 2 and '\n        E 960 b0 78 00' not in midi_allnotes_project_text,
    'midi_allnotes_matches_early_noteoff_render': midi_allnotes_pcm == allnotes_reference_pcm and allnotes_reference_diff_count == 0,
    'midi_allnotes_differs_from_full_note_default': midi_allnotes_pcm != default_pcm and allnotes_default_diff_count > 1000,
    'midi_allsound_event_recorded': midi_allsound_project_text.count('\n        E 960 b0 78 00') == 1 and midi_allsound_project_text.count('\n        E 960 b0 7b 00') == 1,
    'midi_allsound_pretrigger_matches_full_note': allsound_prefix_diff_count == 0,
    'midi_allsound_tail_silent': allsound_tail_stats['peak_fs'] < 0.0001,
    'midi_allsound_differs_from_full_note_default': midi_allsound_pcm != default_pcm and allsound_default_diff_count > 1000,
    'sample_rate_44100_nonzero': pcm24_stats(sample_rate_44100_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(sample_rate_44100_pcm)['peak_fs'] > 0.001,
    'sample_rate_96000_nonzero': pcm24_stats(sample_rate_96000_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(sample_rate_96000_pcm)['peak_fs'] > 0.001,
    'sample_rate_88200_nonzero': pcm24_stats(sample_rate_88200_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(sample_rate_88200_pcm)['peak_fs'] > 0.001,
    'sample_rate_192000_nonzero': pcm24_stats(sample_rate_192000_pcm)['nonzero_fraction'] > 0.05 and pcm24_stats(sample_rate_192000_pcm)['peak_fs'] > 0.001,
    'real_host_scale_1x_editor_geometry': scale_1x['editor_open_ready'] and scale_1x['plugin_child_width'] == 1280 and scale_1x['plugin_child_height'] == 720,
    'real_host_scale_125x_editor_geometry': scale_125x['editor_open_ready'] and scale_125x['plugin_child_width'] == 1600 and scale_125x['plugin_child_height'] == 900,
    'real_host_nonunit_scale_width_ratio': abs(scale_width_ratio - 1.25) < 0.000001,
    'a11_osc1_visible_playable_control': a11_report['status'] == 'passed',
    'cutoff_direct_state_param': cutoff_direct_state['first_param'] is not None and abs(cutoff_direct_state['first_param'] - 0.8999999761581421) < 0.0001,
    'cutoff_direct_state_scalars': scalars_match(cutoff_direct_state, expected_scalars),
    'pitchbend_direct_state_value': len(pitchbend_direct_state['performance_values']) == 3 and abs(pitchbend_direct_state['performance_values'][2] - 1.0) < 0.000001,
    'pitchbend_min_direct_state_value': len(pitchbend_min_direct_state['performance_values']) == 3 and abs(pitchbend_min_direct_state['performance_values'][2] - 0.0) < 0.000001,
    'performance_direct_state_values': len(performance_direct_state['all_param_values']) > 10 and all(
        abs(performance_direct_state['all_param_values'][index] - 1.0) < 0.000001
        for index in [7, 8, 10]
    ),
    'wheel_direct_state_value': len(wheel_direct_state['all_param_values']) > 7 and abs(wheel_direct_state['all_param_values'][7] - 1.0) < 0.000001,
    'pressure_direct_state_value': len(pressure_direct_state['all_param_values']) > 8 and abs(pressure_direct_state['all_param_values'][8] - 1.0) < 0.000001,
    'sustain_direct_state_value': len(sustain_direct_state['all_param_values']) > 10 and abs(sustain_direct_state['all_param_values'][10] - 1.0) < 0.000001,
    'default_state_param': def_state['first_param'] is not None and abs(def_state['first_param'] - 0.534) < 0.0001,
    'altered_state_param': alt_state['first_param'] is not None and abs(alt_state['first_param'] - 0.8999999761581421) < 0.0001,
    'recipe_identity_serialized': def_state['contains_recipe_identity'] and alt_state['contains_recipe_identity'],
    'stable_scalar_recall': stable_scalar_recall,
    'exact_state_scalars': fixture_scalars_match(exact_state),
    'legacy_state_scalars': fixture_scalars_match(legacy_state),
    'host_program_scalars': rain_scalars_match(host_program_state),
    'exact_rain_state_scalars': rain_scalars_match(exact_rain_state),
    'host_program_value': rain_program_match(host_program_state),
    'exact_rain_program_value': rain_program_match(exact_rain_state),
    'exact_state_has_recipe_identity': exact_state['contains_recipe_identity'],
    'legacy_state_omits_recipe_identity': not legacy_state['contains_recipe_identity'],
}

legacy_expectation_observations = {
    'program_automation_matches_exact_rain_render': automation_pcm == exact_rain_pcm and automation_exact_rain_diff_count == 0,
    'program_automation_differs_from_default': automation_pcm != default_pcm and automation_default_diff_count > 1000,
    'program_automation_envelope_persisted': automation_envelope['present'] and automation_envelope['initial_selects_rain_chain'],
}

result = {
    'status': 'passed' if all(checks.values()) else 'failed',
    'host': 'REAPER Linux evaluation/installation, external unmodified executable',
    'workflow': 'instantiate VST3i, save/reopen projects, exercise direct host program selection, verify withdrawn factory-program automation exposure, archived legacy-lane reopen/save-copy/inert-render behavior and manual recovery, load the checked-in standard Rain Chain and legacy Flood Lock .vstpreset files through REAPER\'s documented full-path TrackFX_SetPreset API and compare them with exact/legacy session-state rendering, exercise simultaneous automation of all seven exposed scalar controls, compare positive and negative MIDI pitch-bend plus simultaneous and separately isolated wheel/pressure/sustain input with direct host parameter state, verify MIDI all-notes-off against an early note-off reference and all-sound-off panic tail silence, restore exact and legacy serialized state, verify malformed/future/duplicate-key/recipe-mismatched state rejection without partial restore, repeat offline bounces, offline-render MIDI note at 44.1/48/88.2/96/192 kHz, and measure real host editor geometry at 1.0x and 1.25x UI scale',
    'factory_program_automation_contract': {
        'exposure': 'factory program kCanAutomate withdrawn; stable parameter ID, manual selection, program list, preset exchange and state recall retained',
        'reaper_new_lane_observation': 'REAPER did not create a new factory-program automation envelope for the nonautomatable parameter',
        'reaper_legacy_lane_observation': 'an archived real pre-upgrade project lane offline-rendered PCM-identically to the unautomated project; reopening did not expose the lane to ReaScript and save-copy dropped it; direct manual program selection recovered Rain Chain exactly',
        'fallback_input_semantics': 'if a host nevertheless emits the stable program ID in processor input, the adapter treats it as a queue-only eventual structural request; this is compatibility tolerance, not a deterministic sample-accurate or offline-render timing promise',
    },
    'vstpreset_probe': {
        'classification': 'scripted third-party host API ingestion through REAPER TrackFX_SetPreset full-path support; not manual preset-browser UI validation',
        'mechanism': 'the checked-in standard VST3 preset container is passed to the real host before note rendering; the host-saved project state must expose Rain Chain scalar/program values and the offline render must be byte-identical to the exact Rain Chain session-state render',
        'fixture_path': str(vstpreset_fixture_path),
        'fixture_len': len(vstpreset_fixture_bytes),
        'fixture_sha256': vstpreset_fixture_sha256,
        'embedded_exact_state_len': len(rain_state_fixture_bytes),
        'embedded_exact_state_sha256': rain_state_fixture_sha256,
        'embedded_exact_state_present': vstpreset_embeds_rain_state,
        'api_log_evidence': vstpreset_build_evidence,
        'legacy_flood_lock': {
            'fixture_path': str(flood_vstpreset_fixture_path),
            'fixture_len': len(flood_vstpreset_fixture_bytes),
            'fixture_sha256': flood_vstpreset_fixture_sha256,
            'embedded_legacy_state_len': len(flood_legacy_fixture_bytes),
            'embedded_legacy_state_sha256': flood_legacy_fixture_sha256,
            'embedded_legacy_state_present': flood_vstpreset_embeds_legacy_state,
            'exact_state_fixture_len': len(flood_exact_fixture_bytes),
            'exact_state_fixture_sha256': flood_exact_fixture_sha256,
            'api_log_evidence': flood_vstpreset_build_evidence,
            'comparison': 'offline render must be byte-identical to both exact and legacy Flood Lock session-state renders; this remains scripted API ingestion, not manual preset-browser validation',
        },
    },
    'invalid_state_rejection_probe': {
        'mechanism': 'each negative project replaces the duplicated component/controller state payload with malformed JSON, a future envelope version, duplicate-key JSON, or a recipe revision mismatch; rejection must leave the freshly instantiated default render intact rather than partially applying the exact Flood Lock fixture',
        'byte_differences': invalid_state_diffs,
    },
    'midi_mapping_probe': {
        'mechanism': 'maximum positive and minimum negative MIDI pitch-bend channel messages are placed before note onset in separate projects; the direct comparisons set host parameter index 9 (Pitch Bend) to normalized 1.0 or 0.0',
        'midi_event': 'positive E 0 e0 7f 7f (14-bit value 16383); negative E 0 e0 00 00 (14-bit value 0), both at channel 0 before note onset',
        'direct_normalized_value': {'positive': 1.0, 'negative': 0.0},
        'performance_controls': 'mod wheel CC1, channel pressure and sustain CC64 are placed at maximum before note onset in simultaneous and separately isolated projects; each direct comparison is the same custom patch state with only the corresponding host parameter index 7, 8 or 10 stored at normalized 1.0 (all three for the simultaneous comparison)',
        'performance_midi_events': {
            'simultaneous': ['E 0 b0 01 7f', 'E 0 d0 7f 00', 'E 0 b0 40 7f'],
            'wheel': 'E 0 b0 01 7f',
            'pressure': 'E 0 d0 7f 00',
            'sustain': 'E 0 b0 40 7f',
        },
        'lifecycle_controls': 'all-notes-off CC123 and all-sound-off CC120 are placed at PPQ 960 in a control item starting at 1.0s (1.5s project time); all-notes-off is compared byte-exactly with a reference note ending at the same project time, while all-sound-off must match the full-note render before the trigger and become silent after it; automatic note-end CC123 events are accounted for in the event-count checks',
        'sample_rate_probe': 'independent REAPER projects render the same default note at 44.1, 88.2, 96 and 192 kHz; exact WAV channel/rate/frame shape and materially nonzero output validate real host processing across representative supported non-48 kHz rates',
        'lifecycle_midi_events': {
            'all_notes_off': 'E 960 b0 7b 00',
            'all_sound_off': 'E 960 b0 78 00',
        },
    },
    'scale_probe': {
        'mechanism': 'REAPER portable ui_scale setting, floating editor window geometry observed through X11/xdotool in a 1920x1200 Xvfb display',
        'scale_1x': scale_1x,
        'scale_125x': scale_125x,
        'width_ratio': scale_width_ratio,
    },
    'a11_osc1_control_probe': a11_report,
    'checks': checks,
    'legacy_expectation_observations': legacy_expectation_observations,
    'default': {
        'pcm_sha256': hashlib.sha256(default_pcm).hexdigest(),
        **pcm24_stats(default_pcm),
        'project_state': def_state,
    },
    'altered': {
        'pcm_sha256': hashlib.sha256(altered_pcm).hexdigest(),
        **pcm24_stats(altered_pcm),
        'project_state': alt_state,
    },
    'host_program': {
        'pcm_sha256': hashlib.sha256(host_program_pcm).hexdigest(),
        **pcm24_stats(host_program_pcm),
        'project_state': host_program_state,
    },
    'vstpreset_rain': {
        'pcm_sha256': hashlib.sha256(vstpreset_pcm).hexdigest(),
        **pcm24_stats(vstpreset_pcm),
        'project_state': vstpreset_state,
    },
    'vstpreset_flood_lock_legacy': {
        'pcm_sha256': hashlib.sha256(flood_vstpreset_pcm).hexdigest(),
        **pcm24_stats(flood_vstpreset_pcm),
        'project_state': flood_vstpreset_state,
    },
    'host_program_automation': {
        'pcm_sha256': hashlib.sha256(automation_pcm).hexdigest(),
        **pcm24_stats(automation_pcm),
        'project_state': automation_state,
        'program_envelope': automation_envelope,
    },
    'legacy_program_automation_fixture': {
        'path': str(legacy_fixture_path),
        'byte_len': len(fixture_bytes),
        'sha256': fixture_sha256,
        'program_envelope': fixture_envelope,
    },
    'legacy_program_automation': {
        'pcm_sha256': hashlib.sha256(legacy_automation_pcm).hexdigest(),
        **pcm24_stats(legacy_automation_pcm),
        'project_state': legacy_automation_state,
        'program_envelope': legacy_automation_envelope,
        'savecopy_program_envelope': savecopy_envelope,
    },
    'legacy_program_manual_recovery': {
        'pcm_sha256': hashlib.sha256(manual_recovery_pcm).hexdigest(),
        **pcm24_stats(manual_recovery_pcm),
        'project_state': manual_recovery_state,
        'program_envelope': manual_recovery_envelope,
    },
    'cutoff_direct': {
        'pcm_sha256': hashlib.sha256(cutoff_direct_pcm).hexdigest(),
        **pcm24_stats(cutoff_direct_pcm),
        'project_state': cutoff_direct_state,
    },
    'cutoff_automation': {
        'pcm_sha256': hashlib.sha256(cutoff_automation_pcm).hexdigest(),
        **pcm24_stats(cutoff_automation_pcm),
        'parameter_envelope': cutoff_automation_envelope,
        'parameter_envelopes': cutoff_automation_envelopes,
        'automated_scalar_count': len(cutoff_automation_envelopes),
    },
    'pitchbend_direct': {
        'pcm_sha256': hashlib.sha256(pitchbend_direct_pcm).hexdigest(),
        **pcm24_stats(pitchbend_direct_pcm),
        'project_state': pitchbend_direct_state,
    },
    'midi_pitchbend': {
        'pcm_sha256': hashlib.sha256(midi_pitchbend_pcm).hexdigest(),
        **pcm24_stats(midi_pitchbend_pcm),
    },
    'pitchbend_min_direct': {
        'pcm_sha256': hashlib.sha256(pitchbend_min_direct_pcm).hexdigest(),
        **pcm24_stats(pitchbend_min_direct_pcm),
        'project_state': pitchbend_min_direct_state,
    },
    'midi_pitchbend_min': {
        'pcm_sha256': hashlib.sha256(midi_pitchbend_min_pcm).hexdigest(),
        **pcm24_stats(midi_pitchbend_min_pcm),
    },
    'performance_direct': {
        'pcm_sha256': hashlib.sha256(performance_direct_pcm).hexdigest(),
        **pcm24_stats(performance_direct_pcm),
        'project_state': performance_direct_state,
    },
    'midi_performance': {
        'pcm_sha256': hashlib.sha256(midi_performance_pcm).hexdigest(),
        **pcm24_stats(midi_performance_pcm),
    },
    'wheel_direct': {
        'pcm_sha256': hashlib.sha256(wheel_direct_pcm).hexdigest(),
        **pcm24_stats(wheel_direct_pcm),
        'project_state': wheel_direct_state,
    },
    'midi_wheel': {
        'pcm_sha256': hashlib.sha256(midi_wheel_pcm).hexdigest(),
        **pcm24_stats(midi_wheel_pcm),
    },
    'pressure_direct': {
        'pcm_sha256': hashlib.sha256(pressure_direct_pcm).hexdigest(),
        **pcm24_stats(pressure_direct_pcm),
        'project_state': pressure_direct_state,
    },
    'midi_pressure': {
        'pcm_sha256': hashlib.sha256(midi_pressure_pcm).hexdigest(),
        **pcm24_stats(midi_pressure_pcm),
    },
    'sustain_direct': {
        'pcm_sha256': hashlib.sha256(sustain_direct_pcm).hexdigest(),
        **pcm24_stats(sustain_direct_pcm),
        'project_state': sustain_direct_state,
    },
    'midi_sustain': {
        'pcm_sha256': hashlib.sha256(midi_sustain_pcm).hexdigest(),
        **pcm24_stats(midi_sustain_pcm),
    },
    'allnotes_reference': {
        'pcm_sha256': hashlib.sha256(allnotes_reference_pcm).hexdigest(),
        **pcm24_stats(allnotes_reference_pcm),
    },
    'midi_allnotes': {
        'pcm_sha256': hashlib.sha256(midi_allnotes_pcm).hexdigest(),
        **pcm24_stats(midi_allnotes_pcm),
    },
    'midi_allsound': {
        'pcm_sha256': hashlib.sha256(midi_allsound_pcm).hexdigest(),
        **pcm24_stats(midi_allsound_pcm),
        'pretrigger_window': allsound_pretrigger_stats,
        'posttrigger_window': allsound_tail_stats,
    },
    'sample_rate_44100': {
        'pcm_sha256': hashlib.sha256(sample_rate_44100_pcm).hexdigest(),
        **pcm24_stats(sample_rate_44100_pcm),
    },
    'sample_rate_96000': {
        'pcm_sha256': hashlib.sha256(sample_rate_96000_pcm).hexdigest(),
        **pcm24_stats(sample_rate_96000_pcm),
    },
    'sample_rate_88200': {
        'pcm_sha256': hashlib.sha256(sample_rate_88200_pcm).hexdigest(),
        **pcm24_stats(sample_rate_88200_pcm),
    },
    'sample_rate_192000': {
        'pcm_sha256': hashlib.sha256(sample_rate_192000_pcm).hexdigest(),
        **pcm24_stats(sample_rate_192000_pcm),
    },
    'exact_rain_state': {
        'pcm_sha256': hashlib.sha256(exact_rain_pcm).hexdigest(),
        **pcm24_stats(exact_rain_pcm),
        'project_state': exact_rain_state,
    },
    'exact_state': {
        'pcm_sha256': hashlib.sha256(exact_pcm).hexdigest(),
        **pcm24_stats(exact_pcm),
        'project_state': exact_state,
    },
    'legacy_state': {
        'pcm_sha256': hashlib.sha256(legacy_pcm).hexdigest(),
        **pcm24_stats(legacy_pcm),
        'project_state': legacy_state,
    },
    'repeat': {
        'pcm_sha256': hashlib.sha256(repeat_pcm).hexdigest(),
        'pcm_byte_differences_vs_altered': diff_count,
    },
    'default_vs_altered_pcm_byte_differences': changed_pcm_bytes,
    'exact_vs_legacy_pcm_byte_differences': exact_legacy_diff_count,
    'exact_vs_default_pcm_byte_differences': exact_default_changed,
    'vstpreset_vs_exact_rain_pcm_byte_differences': vstpreset_exact_rain_diff_count,
    'vstpreset_vs_default_pcm_byte_differences': vstpreset_default_diff_count,
    'flood_vstpreset_vs_exact_state_pcm_byte_differences': flood_vstpreset_exact_diff_count,
    'flood_vstpreset_vs_legacy_state_pcm_byte_differences': flood_vstpreset_legacy_diff_count,
    'flood_vstpreset_vs_default_pcm_byte_differences': flood_vstpreset_default_diff_count,
    'host_program_vs_exact_rain_pcm_byte_differences': host_exact_rain_diff_count,
    'host_program_vs_default_pcm_byte_differences': host_default_changed,
    'program_automation_vs_exact_rain_pcm_byte_differences': automation_exact_rain_diff_count,
    'program_automation_vs_default_pcm_byte_differences': automation_default_diff_count,
    'legacy_program_automation_vs_exact_rain_pcm_byte_differences': legacy_automation_exact_rain_diff_count,
    'legacy_program_automation_vs_default_pcm_byte_differences': legacy_automation_default_diff_count,
    'legacy_program_automation_vs_unautomated_pcm_byte_differences': legacy_automation_unautomated_diff_count,
    'legacy_program_manual_recovery_vs_exact_rain_pcm_byte_differences': manual_recovery_exact_rain_diff_count,
    'legacy_program_manual_recovery_vs_default_pcm_byte_differences': manual_recovery_default_diff_count,
    'cutoff_automation_vs_direct_pcm_byte_differences': cutoff_automation_direct_diff_count,
    'cutoff_automation_vs_default_pcm_byte_differences': cutoff_automation_default_diff_count,
    'cutoff_automation_repeat_pcm_byte_differences': cutoff_automation_repeat_diff_count,
    'midi_pitchbend_vs_direct_pcm_byte_differences': pitchbend_direct_diff_count,
    'midi_pitchbend_vs_center_default_pcm_byte_differences': pitchbend_default_diff_count,
    'midi_pitchbend_min_vs_direct_pcm_byte_differences': pitchbend_min_direct_diff_count,
    'midi_pitchbend_min_vs_center_default_pcm_byte_differences': pitchbend_min_default_diff_count,
    'midi_performance_vs_direct_pcm_byte_differences': performance_direct_diff_count,
    'midi_performance_vs_center_default_pcm_byte_differences': performance_default_diff_count,
    'midi_wheel_vs_direct_pcm_byte_differences': wheel_direct_diff_count,
    'midi_wheel_vs_center_default_pcm_byte_differences': wheel_default_diff_count,
    'midi_pressure_vs_direct_pcm_byte_differences': pressure_direct_diff_count,
    'midi_pressure_vs_center_default_pcm_byte_differences': pressure_default_diff_count,
    'midi_sustain_vs_direct_pcm_byte_differences': sustain_direct_diff_count,
    'midi_sustain_vs_center_default_pcm_byte_differences': sustain_default_diff_count,
    'midi_allnotes_vs_early_noteoff_pcm_byte_differences': allnotes_reference_diff_count,
    'midi_allnotes_vs_full_note_default_pcm_byte_differences': allnotes_default_diff_count,
    'midi_allsound_pretrigger_vs_full_note_pcm_byte_differences': allsound_prefix_diff_count,
    'midi_allsound_vs_full_note_default_pcm_byte_differences': allsound_default_diff_count,
    'cutoff_automation_repeat': {
        'pcm_sha256': hashlib.sha256(cutoff_repeat_pcm).hexdigest(),
    },
    'files': {
        'default_project': str(projects / 'default.RPP'),
        'altered_project': str(projects / 'altered.RPP'),
        'host_program_project': str(projects / 'host-program.RPP'),
        'vstpreset_rain_project': str(projects / 'vstpreset-rain.RPP'),
        'vstpreset_flood_project': str(projects / 'vstpreset-flood.RPP'),
        'host_program_automation_project': str(projects / 'host-program-automation.RPP'),
        'legacy_program_automation_project': str(projects / 'legacy-program-automation.RPP'),
        'legacy_program_savecopy_project': str(projects / 'legacy-program-savecopy.RPP'),
        'legacy_program_manual_recovery_project': str(projects / 'legacy-program-manual-recovery.RPP'),
        'cutoff_direct_project': str(projects / 'cutoff-direct.RPP'),
        'cutoff_automation_project': str(projects / 'cutoff-automation.RPP'),
        'pitchbend_direct_project': str(projects / 'pitchbend-direct.RPP'),
        'midi_pitchbend_project': str(projects / 'midi-pitchbend.RPP'),
        'pitchbend_min_direct_project': str(projects / 'pitchbend-min-direct.RPP'),
        'midi_pitchbend_min_project': str(projects / 'midi-pitchbend-min.RPP'),
        'performance_direct_project': str(projects / 'performance-direct.RPP'),
        'midi_performance_project': str(projects / 'midi-performance.RPP'),
        'wheel_direct_project': str(projects / 'wheel-direct.RPP'),
        'midi_wheel_project': str(projects / 'midi-wheel.RPP'),
        'pressure_direct_project': str(projects / 'pressure-direct.RPP'),
        'midi_pressure_project': str(projects / 'midi-pressure.RPP'),
        'sustain_direct_project': str(projects / 'sustain-direct.RPP'),
        'midi_sustain_project': str(projects / 'midi-sustain.RPP'),
        'allnotes_reference_project': str(projects / 'allnotes-reference.RPP'),
        'midi_allnotes_project': str(projects / 'midi-allnotes.RPP'),
        'midi_allsound_project': str(projects / 'midi-allsound.RPP'),
        'sample_rate_44100_project': str(projects / 'sample-rate-44100.RPP'),
        'sample_rate_96000_project': str(projects / 'sample-rate-96000.RPP'),
        'sample_rate_88200_project': str(projects / 'sample-rate-88200.RPP'),
        'sample_rate_192000_project': str(projects / 'sample-rate-192000.RPP'),
        'exact_rain_state_project': str(projects / 'exact-rain-state.RPP'),
        'exact_state_project': str(projects / 'exact-state.RPP'),
        'legacy_state_project': str(projects / 'legacy-state.RPP'),
        'invalid_malformed_state_project': str(projects / 'invalid-malformed-state.RPP'),
        'invalid_future_state_project': str(projects / 'invalid-future-state.RPP'),
        'invalid_duplicate_key_state_project': str(projects / 'invalid-duplicate-key-state.RPP'),
        'invalid_recipe_mismatch_state_project': str(projects / 'invalid-recipe-mismatch-state.RPP'),
        'default_render': str(render / 'default.wav'),
        'altered_render': str(render / 'altered.wav'),
        'host_program_render': str(render / 'host-program.wav'),
        'vstpreset_rain_render': str(render / 'vstpreset-rain.wav'),
        'vstpreset_flood_render': str(render / 'vstpreset-flood.wav'),
        'host_program_automation_render': str(render / 'host-program-automation.wav'),
        'legacy_program_automation_render': str(render / 'legacy-program-automation.wav'),
        'legacy_program_manual_recovery_render': str(render / 'legacy-program-manual-recovery.wav'),
        'cutoff_direct_render': str(render / 'cutoff-direct.wav'),
        'cutoff_automation_render': str(render / 'cutoff-automation.wav'),
        'cutoff_automation_repeat_render': str(render / 'cutoff-automation-first.wav'),
        'pitchbend_direct_render': str(render / 'pitchbend-direct.wav'),
        'midi_pitchbend_render': str(render / 'midi-pitchbend.wav'),
        'pitchbend_min_direct_render': str(render / 'pitchbend-min-direct.wav'),
        'midi_pitchbend_min_render': str(render / 'midi-pitchbend-min.wav'),
        'performance_direct_render': str(render / 'performance-direct.wav'),
        'midi_performance_render': str(render / 'midi-performance.wav'),
        'wheel_direct_render': str(render / 'wheel-direct.wav'),
        'midi_wheel_render': str(render / 'midi-wheel.wav'),
        'pressure_direct_render': str(render / 'pressure-direct.wav'),
        'midi_pressure_render': str(render / 'midi-pressure.wav'),
        'sustain_direct_render': str(render / 'sustain-direct.wav'),
        'midi_sustain_render': str(render / 'midi-sustain.wav'),
        'allnotes_reference_render': str(render / 'allnotes-reference.wav'),
        'midi_allnotes_render': str(render / 'midi-allnotes.wav'),
        'midi_allsound_render': str(render / 'midi-allsound.wav'),
        'sample_rate_44100_render': str(render / 'sample-rate-44100.wav'),
        'sample_rate_96000_render': str(render / 'sample-rate-96000.wav'),
        'sample_rate_88200_render': str(render / 'sample-rate-88200.wav'),
        'sample_rate_192000_render': str(render / 'sample-rate-192000.wav'),
        'exact_rain_state_render': str(render / 'exact-rain-state.wav'),
        'exact_state_render': str(render / 'exact-state.wav'),
        'legacy_state_render': str(render / 'legacy-state.wav'),
        'invalid_malformed_state_render': str(render / 'invalid-malformed-state.wav'),
        'invalid_future_state_render': str(render / 'invalid-future-state.wav'),
        'invalid_duplicate_key_state_render': str(render / 'invalid-duplicate-key-state.wav'),
        'invalid_recipe_mismatch_state_render': str(render / 'invalid-recipe-mismatch-state.wav'),
    },
}

report = outdir / 'reaper-smoke.json'
report.write_text(json.dumps(result, indent=2) + '\n')
print(json.dumps(result, indent=2))
if result['status'] != 'passed':
    sys.exit(1)
PY

cp "$RUNDIR/reaper-smoke.json" "$OUTDIR/reaper-smoke.json"
echo "REAPER smoke passed: $OUTDIR/reaper-smoke.json"
