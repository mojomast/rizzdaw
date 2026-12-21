#!/usr/bin/env bash
# Build the Linux Forge release module from a fixed logical checkout location.
# This is a lightweight reproducible-build harness, not host validation.
set -euo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
PLUGIN_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd -P)
REPO_ROOT=$(cd -- "$PLUGIN_ROOT/../.." && pwd -P)
OUTPUT=${1:-"$PLUGIN_ROOT/target/reproducible/libforge_vst3.so"}

WORK=/tmp/forge-vst3-reproducible-build
SRC=$WORK/src
TARGET=$WORK/target
FIXED_CARGO_HOME=$WORK/cargo-home
LOCK=$WORK.lock

if [ -L "$WORK" ]; then
  echo "refusing symlink reproducible-build workspace: $WORK" >&2
  exit 2
fi
if [ -e "$WORK" ]; then
  owner=$(stat -c %u "$WORK" 2>/dev/null || echo unknown)
  if [ "$owner" != "$(id -u)" ] && [ "$owner" != "0" ]; then
    echo "reproducible-build workspace is owned by another user: $WORK" >&2
    exit 2
  fi
fi
mkdir -p "$WORK"

# Open append-only: flock never writes, and this must not truncate a hostile
# symlink target in the shared temporary directory.
exec 9>>"$LOCK"
flock -x 9

cd "$REPO_ROOT"
if [ -n "$(git status --porcelain)" ]; then
  echo "reproducible release builds require a clean committed checkout" >&2
  git status --short >&2
  exit 2
fi

rm -rf "$SRC" "$TARGET"
mkdir -p "$SRC" "$TARGET" "$FIXED_CARGO_HOME"

real_cargo_home=${CARGO_HOME:-$HOME/.cargo}
mkdir -p "$real_cargo_home/registry"
real_registry=$(readlink -f "$real_cargo_home/registry")
rm -rf "$FIXED_CARGO_HOME/registry"
ln -s "$real_registry" "$FIXED_CARGO_HOME/registry"

git archive --format=tar HEAD | tar -x -C "$SRC"

# Keep both the physical checkout and physical cargo registry out of rustc's
# inputs. The fixed paths are part of the reproducible-build contract; the
# remapped paths are what panic/debug metadata may embed in the module.
RUSTFLAGS_FIXED="--remap-path-prefix=$SRC=/rizzdaw --remap-path-prefix=$FIXED_CARGO_HOME/registry/src=/cargo/registry/src"
(
  cd "$SRC/plugins/forge-vst3"
  env \
    CARGO_HOME="$FIXED_CARGO_HOME" \
    CARGO_TARGET_DIR="$TARGET" \
    RUSTFLAGS="$RUSTFLAGS_FIXED" \
    cargo build --locked --release
)

built=$TARGET/release/libforge_vst3.so
if [ ! -f "$built" ]; then
  echo "reproducible build did not produce $built" >&2
  exit 1
fi
if strings "$built" | grep -E '^/(home|tmp)/' >/dev/null; then
  echo "reproducible build leaked an absolute local path into the module" >&2
  exit 1
fi

mkdir -p "$(dirname -- "$OUTPUT")"
cp "$built" "$OUTPUT"

printf 'reproducible Linux module: %s\n' "$OUTPUT"
sha256sum "$OUTPUT"
