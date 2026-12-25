#!/usr/bin/env bash
# Starts the fake Aetheris instance and prepares a throwaway eDEX-DE config pointing at it, then
# prints the exact env + command to launch a debug eDEX-DE against it (for the kwin-mcp session or
# any nested Wayland compositor). Ari's real config, state and keyring are never touched.
#
#   scripts/aetheris-mock/run-edex.sh            # mock in the background, prints the launch line
#   MOCK_LIVE=0 scripts/aetheris-mock/run-edex.sh
#   scripts/aetheris-mock/run-edex.sh --stop     # stop the mock started by this script
#
# Env: MOCK_PORT (8787), MOCK_TOKEN (mock-token), MOCK_LIVE (1), KWIN_SOCKET (the kwin-mcp
# session's Wayland socket name, only to fill in the printed line), EDEX_BIN (default: a snapshot of
# target/debug/edex-de copied to $ROOT/edex-de so a concurrent rebuild can't swap it mid-run),
# AEMOCK_ROOT (/tmp/aemock).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
ROOT="${AEMOCK_ROOT:-/tmp/aemock}"
PORT="${MOCK_PORT:-8787}"
TOKEN="${MOCK_TOKEN:-mock-token}"
LIVE="${MOCK_LIVE:-1}"

if [[ "${1:-}" == "--stop" ]]; then
    if [[ -f "$ROOT/mock.pid" ]] && kill "$(cat "$ROOT/mock.pid")" 2>/dev/null; then
        echo "mock stopped"
    else
        echo "no mock running (from $ROOT/mock.pid)"
    fi
    rm -f "$ROOT/mock.pid"
    exit 0
fi

mkdir -p "$ROOT/config/edex-de" "$ROOT/state" "$ROOT/runtime" "$ROOT/shots"
chmod 700 "$ROOT/runtime"

# Throwaway config: just the instance URL (everything else is eDEX's defaults).
cat > "$ROOT/config/edex-de/config.toml" <<EOF
[aetheris]
url = "http://127.0.0.1:$PORT"
show_thinking = true
EOF

# The binary: a snapshot of the current debug build.
if [[ -z "${EDEX_BIN:-}" ]]; then
    if [[ ! -x "$REPO/target/debug/edex-de" ]]; then
        echo "building edex-de (debug)…" >&2
        (cd "$REPO" && cargo build -p edex-de)
    fi
    cp -f "$REPO/target/debug/edex-de" "$ROOT/edex-de"
    EDEX_BIN="$ROOT/edex-de"
fi

# The mock.
if [[ -f "$ROOT/mock.pid" ]] && kill -0 "$(cat "$ROOT/mock.pid")" 2>/dev/null; then
    echo "mock already running (pid $(cat "$ROOT/mock.pid"))" >&2
else
    if ss -ltn 2>/dev/null | grep -q "127.0.0.1:$PORT "; then
        echo "port $PORT is taken; set MOCK_PORT" >&2
        exit 1
    fi
    MOCK_PORT="$PORT" MOCK_TOKEN="$TOKEN" MOCK_LIVE="$LIVE" MOCK_QUIET=1 \
        nohup python3 "$HERE/mock.py" > "$ROOT/mock.log" 2>&1 &
    echo $! > "$ROOT/mock.pid"
    for _ in $(seq 50); do
        curl -fsS "http://127.0.0.1:$PORT/api/instance" >/dev/null 2>&1 && break
        sleep 0.1
    done
    curl -fsS "http://127.0.0.1:$PORT/api/instance" >/dev/null || { echo "mock did not start; see $ROOT/mock.log" >&2; exit 1; }
    echo "mock running on http://127.0.0.1:$PORT (pid $(cat "$ROOT/mock.pid"), log $ROOT/mock.log)" >&2
fi

WL="${KWIN_SOCKET:-<socket>}"
cat <<EOF

# Launch eDEX-DE against the mock inside the kwin-mcp session (or another nested compositor).
# The kwin-mcp session SHARES XDG_RUNTIME_DIR=/run/user/$(id -u) with the real desktop, so eDEX gets a
# private runtime dir (its ipc.sock lands in $ROOT/runtime/edex-de/) and WAYLAND_DISPLAY must then be
# the ABSOLUTE socket path: /run/user/$(id -u)/<socket name session_start printed> (or set KWIN_SOCKET).
EDEX_TEST_AETHERIS_TOKEN=$TOKEN XDG_CONFIG_HOME=$ROOT/config XDG_STATE_HOME=$ROOT/state XDG_RUNTIME_DIR=$ROOT/runtime WAYLAND_DISPLAY=/run/user/$(id -u)/$WL RUST_LOG=info $EDEX_BIN run --no-hypr

# kwin-mcp launch_app form:
#   command: $EDEX_BIN run --no-hypr
#   env:     {"EDEX_TEST_AETHERIS_TOKEN": "$TOKEN", "XDG_CONFIG_HOME": "$ROOT/config", "XDG_STATE_HOME": "$ROOT/state", "XDG_RUNTIME_DIR": "$ROOT/runtime", "WAYLAND_DISPLAY": "/run/user/$(id -u)/$WL", "RUST_LOG": "info"}

# Drive it from a normal shell (the IPC socket is in the private runtime dir):
#   XDG_RUNTIME_DIR=$ROOT/runtime $EDEX_BIN ipc show aetheris        # the Aetheris app window
#   XDG_RUNTIME_DIR=$ROOT/runtime $EDEX_BIN ipc show sidebar-left    # the chat sidebar (SUPER+A)
#   XDG_RUNTIME_DIR=$ROOT/runtime $EDEX_BIN ipc screenshot-scene     # JSON of the texts eDEX drew
# The boot splash takes ~5 s; any key (kwin keyboard_key "space") skips it.
# Stop the mock:  $HERE/run-edex.sh --stop
EOF
