-- Keybindings. Shell overlays are toggled through `edex-de ipc` so they work even when an
-- application window has focus.
local mod = "SUPER"
local ipc = function(args)
    return hl.dsp.exec_cmd("edex-de ipc " .. args)
end

-- Shell overlays. Tapping the Super (Windows) key on its own opens the launcher; it fires on
-- release. Hyprland still fires it after a combination with another modifier (Super+Alt), so
-- eDEX ignores a tap that comes right after another shortcut (`launcher-tap`).
hl.bind(mod .. " + Super_L", ipc("action launcher-tap"), { release = true, description = "Launcher (tap Super)" })
hl.bind(mod .. " + space", ipc("toggle launcher"), { description = "Launcher" })
hl.bind(mod .. " + comma", ipc("toggle settings"), { description = "Settings" })
hl.bind(mod .. " + S", ipc("toggle settings"), { description = "Settings" })
-- SUPER + Left Alt (tapped, fires on release so SUPER+ALT+key combinations are unaffected):
-- switch between the two themes chosen in Settings → Hotkeys.
hl.bind(mod .. " + Alt_L", ipc("action theme-pair"), { release = true, description = "Switch between the two themes" })
hl.bind(mod .. " + P", ipc("toggle privacy"), { description = "Privacy panel" })
hl.bind(mod .. " + N", ipc("toggle notifications"), { description = "Notifications" })
-- Desktop mode (Hybrid/Modern/Minimal presets): sidebars, drop-down terminal, cheatsheet.
hl.bind(mod .. " + A", ipc("toggle sidebar-left"), { description = "Left sidebar" })
hl.bind(mod .. " + SHIFT + A", ipc("toggle aetheris"), { description = "Aetheris app" })
hl.bind(mod .. " + SHIFT + P", ipc("toggle link"), { description = "eDEX Link (phone) app" })
hl.bind(mod .. " + grave", ipc("toggle terminal"), { description = "Drop-down terminal" })
hl.bind(mod .. " + slash", ipc("toggle cheatsheet"), { description = "Keybinding cheatsheet" })
hl.bind(mod .. " + CTRL + P", ipc("action next-preset"), { description = "Next look preset" })
hl.bind(mod .. " + SHIFT + V", ipc("action clipboard"), { description = "Clipboard history" })
hl.bind(mod .. " + SHIFT + D", ipc("action aetheris-dictate"), { description = "Dictate to Aetheris" })
hl.bind(mod .. " + period", ipc("action emoji"), { description = "Emoji picker" })
hl.bind(mod .. " + SHIFT + R", ipc("action record"), { description = "Start/stop screen recording" })
hl.bind(mod .. " + Escape", ipc("toggle power"), { description = "Power menu" })
hl.bind(mod .. " + Return", ipc("focus terminal"), { description = "Focus the eDEX terminal" })
hl.bind(mod .. " + F1", ipc("focus filesystem"), { description = "Focus the file panel" })

-- Applications
hl.bind(mod .. " + SHIFT + Return", hl.dsp.exec_cmd("kitty"), { description = "Open kitty" })
-- Files: Dolphin (falls back to ranger in an eDEX terminal tab when Dolphin is missing);
-- SUPER+ALT+E always opens ranger in the file panel's directory.
hl.bind(mod .. " + E", hl.dsp.exec_cmd("command -v dolphin >/dev/null && exec dolphin || exec edex-de ipc files"), { description = "File manager (Dolphin or ranger)" })
hl.bind(mod .. " + ALT + E", ipc("files"), { description = "ranger in the file panel's folder" })
hl.bind(mod .. " + B", hl.dsp.exec_cmd("xdg-open https://"), { description = "Web browser" })

-- Window management
hl.bind(mod .. " + Q", hl.dsp.window.close(), { description = "Close window" })
hl.bind(mod .. " + SHIFT + Q", hl.dsp.window.kill(), { description = "Kill window" })
-- Maximize (the □ button): the window gets the full width; the shell hides its side panels
-- while it is maximized and keeps the tab strip with the window controls visible.
hl.bind(mod .. " + F", hl.dsp.window.fullscreen({ action = "toggle", mode = "maximized" }), { description = "Maximize window" })
-- True fullscreen over everything (games, video).
hl.bind(mod .. " + SHIFT + F", hl.dsp.window.fullscreen({ action = "toggle", mode = "fullscreen" }), { description = "Fullscreen window" })
-- Exclusive fullscreen: the fullscreen app gets the whole screen (no top-edge reveal); the same
-- keys give the bars back. Works over fullscreen apps.
hl.bind(mod .. " + SHIFT + X", ipc("action exclusive"), { description = "Exclusive fullscreen on/off" })
-- Minimize (the ↓ button): the window becomes a tab in the centre panel; click it to restore.
hl.bind(mod .. " + M", hl.dsp.window.move({ workspace = "special:minimized", follow = false }), { description = "Minimize window" })
-- Hide/show the file and system side panels for every app.
hl.bind(mod .. " + CTRL + F", ipc("action side-panels"), { description = "Hide/show the side panels" })
hl.bind(mod .. " + V", hl.dsp.window.float({ action = "toggle" }), { description = "Float / tile window" })
hl.bind(mod .. " + C", hl.dsp.window.center(), { description = "Center window" })
hl.bind(mod .. " + T", hl.dsp.window.pseudo(), { description = "Pseudo-tile window" })
hl.bind(mod .. " + J", hl.dsp.layout("togglesplit"), { description = "Toggle split direction" })
hl.bind(mod .. " + G", hl.dsp.group.toggle(), { description = "Toggle window group" })
hl.bind(mod .. " + Tab", ipc("toggle overview"), { description = "Workspace overview" })
hl.bind(mod .. " + ALT + Tab", hl.dsp.window.cycle_next(), { description = "Next window" })
hl.bind(mod .. " + SHIFT + Tab", hl.dsp.window.cycle_next({ prev = true }), { description = "Previous window" })

for key, dir in pairs({ H = "left", L = "right", K = "up", J = "down" }) do
    if key ~= "J" then
        hl.bind(mod .. " + " .. key, hl.dsp.focus({ direction = dir }), { description = "Focus " .. dir })
    end
    hl.bind(mod .. " + SHIFT + " .. key, hl.dsp.window.move({ direction = dir }), { description = "Move window " .. dir })
    hl.bind(mod .. " + CTRL + " .. key, hl.dsp.window.resize({ x = (dir == "left" and -40) or (dir == "right" and 40) or 0, y = (dir == "up" and -40) or (dir == "down" and 40) or 0, relative = true }), { description = "Resize window " .. dir })
end
for key, dir in pairs({ left = "left", right = "right", up = "up", down = "down" }) do
    hl.bind(mod .. " + " .. key, hl.dsp.focus({ direction = dir }), { description = "Focus " .. dir })
    hl.bind(mod .. " + SHIFT + " .. key, hl.dsp.window.move({ direction = dir }), { description = "Move window " .. dir })
end

-- Workspaces
for i = 1, 10 do
    local key = i % 10
    hl.bind(mod .. " + " .. key, hl.dsp.focus({ workspace = i }), { description = "Workspace " .. i })
    hl.bind(mod .. " + SHIFT + " .. key, hl.dsp.window.move({ workspace = i }), { description = "Send window to workspace " .. i })
    hl.bind(mod .. " + CTRL + " .. key, hl.dsp.window.move({ workspace = i, follow = true }), { description = "Move window to workspace " .. i })
end
hl.bind(mod .. " + Z", hl.dsp.workspace.toggle_special("scratch"), { description = "Scratchpad" })
-- (SUPER+SHIFT+S is the region screenshot.)
hl.bind(mod .. " + ALT + S", hl.dsp.window.move({ workspace = "special:scratch" }), { description = "Move window to the scratchpad" })
hl.bind(mod .. " + mouse_down", hl.dsp.focus({ workspace = "e+1" }), { description = "Next workspace" })
hl.bind(mod .. " + mouse_up", hl.dsp.focus({ workspace = "e-1" }), { description = "Previous workspace" })
hl.bind(mod .. " + bracketright", hl.dsp.focus({ workspace = "e+1" }), { description = "Next workspace" })
hl.bind(mod .. " + bracketleft", hl.dsp.focus({ workspace = "e-1" }), { description = "Previous workspace" })

-- Mouse
hl.bind(mod .. " + mouse:272", hl.dsp.window.drag(), { mouse = true, description = "Move window (drag)" })
hl.bind(mod .. " + mouse:273", hl.dsp.window.resize(), { mouse = true, description = "Resize window (drag)" })

-- Session
local share = os.getenv("EDEX_SHARE_DIR")
local hypr_share = (share ~= nil and share ~= "") and (share .. "/hypr") or "/usr/share/edex-de/hypr"
-- Locks directly (works even when hypridle is not running).
hl.bind(mod .. " + SHIFT + L", hl.dsp.exec_cmd("pidof hyprlock || hyprlock --config " .. hypr_share .. "/hyprlock.conf"), { description = "Lock the screen" })
-- Lid: logind suspends by default. For other lid actions (Settings → Power) the shell holds a
-- logind lid inhibitor and acts on this event itself.
hl.bind("switch:on:Lid Switch", ipc("action lid-close"), { locked = true, description = "Lid closed" })
hl.bind(mod .. " + CTRL + R", hl.dsp.exec_cmd("hyprctl reload && edex-de ipc reload"), { description = "Reload Hyprland and eDEX" })

-- Screenshots (grim + slurp → clipboard and ~/Pictures/Screenshots)
local shot_dir = os.getenv("HOME") .. "/Pictures/Screenshots"
hl.bind("Print", hl.dsp.exec_cmd("mkdir -p " .. shot_dir .. " && grim " .. shot_dir .. "/$(date +%Y%m%d-%H%M%S).png && edex-de ipc notify Screenshot saved"), { description = "Screenshot to file" })
hl.bind(mod .. " + SHIFT + S", hl.dsp.exec_cmd("grim -g \"$(slurp)\" - | wl-copy && edex-de ipc notify Screenshot copied to clipboard"), { description = "Screenshot region to clipboard" })
hl.bind(mod .. " + SHIFT + Print", hl.dsp.exec_cmd("mkdir -p " .. shot_dir .. " && grim -g \"$(slurp)\" " .. shot_dir .. "/$(date +%Y%m%d-%H%M%S).png"), { description = "Screenshot region to file" })

-- Media keys route through the shell so the OSD is shown.
hl.bind("XF86AudioRaiseVolume", ipc("audio volume +5"), { locked = true, repeating = true, description = "Volume up" })
hl.bind("XF86AudioLowerVolume", ipc("audio volume -5"), { locked = true, repeating = true, description = "Volume down" })
hl.bind("XF86AudioMute", ipc("audio mute"), { locked = true, description = "Mute" })
hl.bind("XF86AudioMicMute", ipc("audio mic-mute"), { locked = true, description = "Mute microphone" })
hl.bind("XF86MonBrightnessUp", ipc("brightness +5"), { locked = true, repeating = true, description = "Brightness up" })
hl.bind("XF86MonBrightnessDown", ipc("brightness -5"), { locked = true, repeating = true, description = "Brightness down" })
hl.bind("XF86AudioNext", hl.dsp.exec_cmd("playerctl next"), { locked = true, description = "Next track" })
hl.bind("XF86AudioPause", hl.dsp.exec_cmd("playerctl play-pause"), { locked = true, description = "Play/pause" })
hl.bind("XF86AudioPlay", hl.dsp.exec_cmd("playerctl play-pause"), { locked = true, description = "Play/pause" })
hl.bind("XF86AudioPrev", hl.dsp.exec_cmd("playerctl previous"), { locked = true, description = "Previous track" })
hl.bind("XF86PowerOff", ipc("toggle power"), { locked = true, description = "Power menu" })
