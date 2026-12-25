# Aetheris mock instance

A fake Aetheris instance (the web app's public routes) so a debug eDEX-DE can be run, clicked through
and screenshotted against realistic data, to compare with the real web app. Python 3 standard
library only. All data is fictional and kept in memory: POSTs change what later GETs return; a
restart resets everything.

- `mock.py`: the server.
- `run-edex.sh`: starts the mock, writes a throwaway eDEX config, prints the exact launch line.

## Run the mock alone

```sh
python3 scripts/aetheris-mock/mock.py                     # http://127.0.0.1:8787, token "mock-token"
MOCK_PORT=8799 MOCK_TOKEN=abc MOCK_LIVE=1 python3 scripts/aetheris-mock/mock.py
curl -H 'Authorization: Bearer mock-token' 'http://127.0.0.1:8787/api/a/threads?rooms=1'
```

| env | default | |
|---|---|---|
| `MOCK_PORT` (or `PORT`) | `8787` | listens on 127.0.0.1 only |
| `MOCK_TOKEN` | `mock-token` | the only Bearer token accepted (`/api/instance` and `/api/device/pair` need none) |
| `MOCK_LIVE` | off | `1`: aurora-site's worker keeps working: a turn with streamed thinking, bash calls and results and streamed text, then the next turn a few seconds later |
| `MOCK_QUIET` | off | `1`: no request log |
| `MOCK_PENDING` | `3` | messages waiting for Aetheris at start ("N messages waiting · Read now") |
| `MOCK_CONTROL_LOG` | `/tmp/aemock/control.log` | one JSON line per owner-control call (`{ts, method, path, body, status}`) |

What's in it: `main` (with the weekly `usage` object: green, 57 % used vs 60 % pace, resets next
Sunday 7:00, cap 6), 9 projects covering every worker state (running with an open turn, running,
background with `waiting_on`, background from recent activity, idle, suspended, a paused project), an
archived project (`multiforge`), a pending question (nightjar-cli, also in `main`), notices, a failed
turn, and two group rooms: `group:andrew` (Andrew: cei, red-wagon-rentals, andrew-aetheris) and its
subgroup `group:lackner-lgi` ("Lackner/LGI": lackner-boot, sixinone-docker). Owner settings: 4
devices (this desktop is id 13 with `admin` and `ui`), 4 guests (one suspended, one with an open
invite), an agent token, an audit log.

Behaviour: a message is echoed on the stream with its `client_id` and `surface`, then a scripted turn
answers (Aetheris in `main` or with `to: "aetheris"`, else the project's worker). `#silent` is never
answered, `#noreply` ends without a reply, `#stall` goes quiet with an open tool call. Room messages get
an agent's reply. `control` follows the protocol's 409 rules (`interrupt` ends a running turn with
status `interrupted`); answering a question emits `question_answered` in both threads; adding a
sensitive scope on `/api/devices` answers `403 {reauth: true}` like the real server for devices.

Routes: `GET /api/instance`, `POST /api/device/pair|rotate|results`, `GET /api/device/me`,
`GET|POST /api/device/presence`, `GET /api/device/channel` (SSE: `hello`, `presence`, pings),
`GET|PUT /api/settings`, `/api/a/info|status|threads[?rooms=1]|threads/<id>/events|threads/<id>/messages|threads/<id>/control|questions/<qid>/answer|stream|search|usage|usage/priority|attachments[/<id>]|stt|tts`
(`tts` answers 404 = voice off), `GET /api/a/control`, `POST /api/a/control/hold|stop-agents|read-now`, `GET|POST /api/devices|guests|groups`, `GET /api/audit`,
`GET /api/owner/instance`. Pings every 10 s on both SSE streams.

## Owner controls

`GET /api/a/control` answers `{hold, main: {busy, pending, activity}, agents: {live, cap}}`.
`POST control/hold {"action": "stop"}` puts Aetheris on hold (`{killed, tools, dropped}`; the next owner
message to `main` clears it), `{"action": "resume"}` clears it; `POST control/stop-agents` without
`confirm: true` answers `409 {error, would_stop}`, with it stops every live agent; `POST control/read-now`
empties the waiting count. Each emits `control` events and a live-only `notice` ("Got it — …") on `main`.
Every owner-control call and every `threads/<id>/control` is logged with its method, path, body and
status to `MOCK_CONTROL_LOG` and to `GET /mock/control-log`:

```sh
curl -s -H 'Authorization: Bearer mock-token' http://127.0.0.1:8787/mock/control-log
tail -f /tmp/aemock/control.log
```

## Run eDEX-DE against it (by hand)

```sh
cargo build -p edex-de
scripts/aetheris-mock/run-edex.sh          # starts the mock, prints the env + command
scripts/aetheris-mock/run-edex.sh --stop
```

It writes `/tmp/aemock/config/edex-de/config.toml` with only `[aetheris] url = "http://127.0.0.1:8787"`,
copies `target/debug/edex-de` to `/tmp/aemock/edex-de` (so a concurrent rebuild can't replace the binary
mid-run; set `EDEX_BIN` to use another one) and uses `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and
`XDG_RUNTIME_DIR` under `/tmp/aemock`, so the real config, state, IPC socket and keyring are never
touched. `EDEX_TEST_AETHERIS_TOKEN` (debug builds only) replaces the keyring lookup.

## Run it in an isolated KWin session (kwin-mcp) and screenshot it

Load the tools: `ToolSearch "select:mcp__kwin__session_start,mcp__kwin__session_stop,mcp__kwin__launch_app,mcp__kwin__screenshot,mcp__kwin__mouse_click,mcp__kwin__keyboard_type,mcp__kwin__keyboard_key,mcp__kwin__read_app_log"`.

1. `scripts/aetheris-mock/run-edex.sh` (mock up on :8787).
2. `session_start` (1920x1080). Note the socket name it prints, e.g. `wayland-mcp-2132986-1798164943`.
   The session **shares** `XDG_RUNTIME_DIR=/run/user/1000` with the real desktop, so eDEX gets its own
   runtime dir and an **absolute** `WAYLAND_DISPLAY`.
3. `launch_app`:
   - command: `/tmp/aemock/edex-de run --no-hypr`
   - env: `{"EDEX_TEST_AETHERIS_TOKEN": "mock-token", "XDG_CONFIG_HOME": "/tmp/aemock/config", "XDG_STATE_HOME": "/tmp/aemock/state", "XDG_RUNTIME_DIR": "/tmp/aemock/runtime", "WAYLAND_DISPLAY": "/run/user/1000/<socket>", "RUST_LOG": "info"}`
4. Wait ~5 s (`read_app_log` shows `aetheris device channel open` once it's connected), then
   `keyboard_key "space"` to skip the boot splash.
5. From a normal shell: `XDG_RUNTIME_DIR=/tmp/aemock/runtime /tmp/aemock/edex-de ipc show aetheris`
   (the Aetheris app window on `main`; `show sidebar-left` for the sidebar, or `keyboard_key "super+a"`).
   `ipc screenshot-scene` returns the drawn texts as JSON (handy to check state without an image).
6. `screenshot` with `max_edge: 0` for full resolution; the PNG path is in the result. Copy it out
   (e.g. to `/tmp/aeshots/`): the session's screenshot dir is deleted on `session_stop`.
   Click rail entries to switch threads (collapsed rail at x≈45: main y≈96, aurora-site y≈128, then
   one entry every 32 px), click the composer (≈980, 979), `keyboard_type`, `keyboard_key "Return"`.
7. Always `session_stop`, then `scripts/aetheris-mock/run-edex.sh --stop`.

To restart eDEX against a restarted mock, restart eDEX too: event ids start over, so an eDEX that
remembers the old ids would resume the stream from the wrong place. A killed eDEX may hold on to
SIGTERM for a while; `kill -9` it, or just `session_stop`.
