#!/usr/bin/env bash
set -euo pipefail

: "${REAPER_BIN:?}"
: "${OPEN_EDITOR_SCRIPT:?}"
: "${LUA_LOG:?}"
: "${GEOMETRY_LOG:?}"

rm -f "$LUA_LOG" "$GEOMETRY_LOG"
"$REAPER_BIN" -nosplash -ignoreerrors -new "$OPEN_EDITOR_SCRIPT" \
  >"$GEOMETRY_LOG.stdout" 2>&1 &
pid=$!

ready=false
for _ in $(seq 1 240); do
  if [ -f "$LUA_LOG" ] && grep -q '^ready .*open=true' "$LUA_LOG"; then
    ready=true
    break
  fi
  sleep 0.05
done

if [ "$ready" = true ]; then
  ids=$(xdotool search --onlyvisible --name 'VST3i: Forge' 2>/dev/null || true)
  for id in $ids; do
    name=$(xdotool getwindowname "$id" 2>/dev/null || true)
    geometry=$(xdotool getwindowgeometry "$id" 2>/dev/null || true)
    width=$(printf '%s\n' "$geometry" | sed -n 's/.*Geometry: \([0-9][0-9]*\)x\([0-9][0-9]*\).*/\1/p' | head -1)
    height=$(printf '%s\n' "$geometry" | sed -n 's/.*Geometry: \([0-9][0-9]*\)x\([0-9][0-9]*\).*/\2/p' | head -1)
    if [ -n "$width" ] && [ -n "$height" ]; then
      {
        printf 'window=%s\n' "$id"
        printf 'name=%s\n' "$name"
        printf 'width=%s\n' "$width"
        printf 'height=%s\n' "$height"
      } >"$GEOMETRY_LOG"
      xwininfo -tree -id "$id" >"$GEOMETRY_LOG.tree" 2>/dev/null || true
      break
    fi
  done
fi

wait "$pid" 2>/dev/null || true
[ -f "$GEOMETRY_LOG" ]
[ -f "$GEOMETRY_LOG.tree" ]
grep -q '^width=[0-9]' "$GEOMETRY_LOG"
grep -q '^height=[0-9]' "$GEOMETRY_LOG"
