#!/usr/bin/env bash
# Render every shipped look preset with demo data to PNGs (offscreen; no Wayland needed, a GPU
# or Mesa's lavapipe/llvmpipe is enough): scripts/render-presets.sh OUTDIR [EDEX_DE_BINARY]
# Writes OUTDIR/<preset>.png and OUTDIR/<preset>-sidebar.png.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:?usage: render-presets.sh OUTDIR [EDEX_DE_BINARY]}
BIN=${2:-}
if [ -z "$BIN" ]; then
    cargo build --manifest-path "$ROOT/Cargo.toml" -p edex-de --quiet
    BIN="$ROOT/target/debug/edex-de"
fi
SIZE=${EDEX_PREVIEW_SIZE:-1920x1200}
mkdir -p "$OUT"
# The shipped presets and themes only: no user presets or themes from this machine.
EMPTY=$(mktemp -d)
trap 'rm -rf "$EMPTY"' EXIT
export XDG_CONFIG_HOME="$EMPTY" EDEX_SHARE_DIR="$ROOT/share"
for preset in classic hybrid modern minimal; do
    # Classic has no sidebars (its panels are always on screen); show the launcher instead.
    side=right
    [ "$preset" = classic ] && side=launcher
    "$BIN" render-preview --preset "$preset" --size "$SIZE" --out "$OUT/$preset.png"
    "$BIN" render-preview --preset "$preset" --overlay "$side" --size "$SIZE" --out "$OUT/$preset-sidebar.png"
done
