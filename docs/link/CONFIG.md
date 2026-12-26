# eDEX Link configuration

`[link]` in `~/.config/edex-de/config.toml` (Settings → Bluetooth → eDEX Link). Older configs
with only `enabled` still load; missing keys take the defaults.

| Key | Default | Used by |
|---|---|---|
| `enabled` | `false` | shell: `systemctl --user enable/disable --now edex-linkd` |
| `port` | `47820` | daemon (`EDEX_LINK_PORT`) |
| `download_dir` | `""` = `~/Downloads/eDEX Link` | daemon (`EDEX_LINK_DOWNLOAD_DIR`) |
| `clipboard_auto` | `true` | shell: `wl-paste --watch` → `clip.set` to the phone |
| `call_pause_media` | `true` | shell: pauses MPRIS on `call.ringing` |
| `notif_blocked_apps` | `[]` | shell: mirrored notifications from these packages/app names are dropped |
| `low_battery_toast` | `true` | shell: toast when the phone crosses 15 % (not charging) |
| `disable_lan`, `disable_bt`, `disable_p2p`, `disable_tailnet`, `disable_relay` | `false` | daemon: read straight from `[link]` in config.toml at start, and from `EDEX_LINK_DISABLE=lan,bt,…` (`link-daemon/src/disable.rs`; either one disables): the link is neither started nor announced |
| `kdeconnect` | `""` | the one-time KDE Connect prompt's answer (`off` / `keep`) |

## How the daemon gets them

`edex-linkd` is a separate user service. The shell writes
`$XDG_CONFIG_HOME/edex-link/daemon.env` (only when its content changes) at start, when Link is
turned on, and on every change in the settings page; the unit reads it with
`EnvironmentFile=-%E/edex-link/daemon.env`. A change while the daemon runs triggers
`systemctl --user try-restart edex-linkd`. Environment variables set by hand in the unit win the
same way as any systemd environment.

## KDE Connect

When Link is turned on (or a phone pairs) and `kdeconnectd` runs or autostarts
(`$XDG_CONFIG_DIRS/autostart/org.kde.kdeconnect.daemon.desktop` without a hiding user copy),
the PHONE panel asks once. "Turn off" writes `~/.config/autostart/org.kde.kdeconnect.daemon.desktop`
with `Hidden=true` and stops `kdeconnectd`; the answer is stored as `link.kdeconnect`.

## Screenshots without a phone

`EDEX_PREVIEW_LINK=bt-off,kde,fsmenu,off edex-de render-preview --preset classic --overlay link --out x.png`
renders the demo Link state (paired phone, texts, a transfer, notifications) with the extra states.
