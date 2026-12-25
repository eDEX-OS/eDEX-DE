# IPC protocol

Socket: `$XDG_RUNTIME_DIR/edex-de/ipc.sock` (mode 0600). One JSON object per line, one reply per request.

Request objects carry `"cmd"` (kebab-case) plus fields:

| cmd | fields | effect |
|---|---|---|
| `ping` | | `{"ok":true,"data":{"version":…,"uptime_secs":…}}` |
| `toggle` / `show` / `hide` | `target` (see below) | overlay control; `hide` only closes the target if it is the open one |
| `focus` | `target`: `terminal` or `filesystem` (alias `files`) | shell panel focus (desktop looks: toggles the drop-down terminal / file sidebar) |
| `audio` | `op`: `volume` (+`delta` or `set`, capped at 150), `mute`, `mic-mute` | wpctl + OSD |
| `brightness` | `delta` | brightnessctl + OSD |
| `theme` | `name` | switch and save the theme (the error lists the available ones) |
| `preset` | `name` (optional) | without `name`: `data` = `{"active","battery_saver","presets":[{"id","name","builtin","extends"}]}`; with it: switch the look live |
| `reload` | | re-read config, regenerate the Hyprland export |
| `state` | | JSON snapshot (version, frames, gpu, outputs, Hyprland, overlay, focus, terminal, input, theme, status) |
| `screenshot-scene` | | rect count and visible strings of the primary canvas (for tests) |
| `notify` | `summary`, `body` | local notification |
| `files` | `path` (optional, `file://` accepted) | open ranger in a new terminal tab |
| `action` | `name` (see below) | shell actions |
| `quit` | | exit the shell (the user service restarts it) |

Targets: `launcher`, `settings`, `privacy`, `notifications`, `power`, `sidebar-left` (CLI alias `left`),
`sidebar-right` (`right`), `terminal`, `cheatsheet` (`keys`), `overview`, `gallery` (`looks`),
`aetheris` (`aetheris-app`), `link` (`phone`). The JSON wire format takes the canonical names only.
In desktop looks `notifications` opens the right sidebar.

Actions: `install`, `lock`, `new-tab`, `keyboard`, `clipboard`, `emoji`, `aetheris`, `aetheris-dictate`,
`aetheris-pair:<code>`, `next-preset`, `theme-pair`, `record`, `exclusive`, `side-panels`, `macro:<n>`,
`update-installed`, `lid-close`, `toast-open`, `launcher-tap` (Super released alone),
`aetheris-test-notify` (self-test).

Replies: `{"ok":true}`, `{"ok":true,"data":…}` or `{"ok":false,"error":"…"}`.

The `edex-de ipc` CLI turns arguments into requests: `edex-de ipc audio volume +5`,
`edex-de ipc toggle launcher`, `edex-de ipc state`; `edex-de ipc help` lists every command.
It prints the reply as one JSON line on stdout and exits 0 when `ok` is true, 1 when the shell
refused the request, 2 for bad arguments (message on stderr) and 3 when the shell is not running.
